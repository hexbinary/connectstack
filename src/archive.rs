//! The one file inside Garmin's original-file zip (ADR-0002 §8).
//!
//! Garmin serves an activity's original upload as a zip holding a single
//! FIT file, deflated, with its sizes in a data descriptor rather than the
//! local header. This reads exactly that: the central directory, one
//! entry, stored or deflated, CRC checked, size capped. Not a general zip
//! reader: no ZIP64, no encryption, no multi-file archives.

use crate::Error;

/// The most a FIT file may unpack to. A long activity's FIT file is a few
/// megabytes; anything near this is not one.
const MAX_SIZE: usize = 256 * 1024 * 1024;

const LOCAL_HEADER: u32 = 0x0403_4b50;
const CENTRAL_HEADER: u32 = 0x0201_4b50;
const END_OF_DIRECTORY: u32 = 0x0605_4b50;

fn invalid(reason: &'static str) -> Error {
    Error::Archive { reason }
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, Error> {
    bytes
        .get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| invalid("truncated"))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, Error> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| invalid("truncated"))
}

fn usize_at32(bytes: &[u8], at: usize) -> Result<usize, Error> {
    usize::try_from(u32_at(bytes, at)?).map_err(|_| invalid("size out of range"))
}

/// The single file in `zip`.
pub(crate) fn single_file(zip: &[u8]) -> Result<Vec<u8>, Error> {
    // The end-of-directory record is 22 bytes plus a comment of up to
    // 65,535: search backwards for its signature within that window.
    let earliest = zip.len().saturating_sub(22 + usize::from(u16::MAX));
    let end = (earliest..=zip.len().saturating_sub(22))
        .rev()
        .find(|&at| u32_at(zip, at).ok() == Some(END_OF_DIRECTORY))
        .ok_or_else(|| invalid("not a zip"))?;
    if u16_at(zip, end + 10)? != 1 {
        return Err(invalid("expected exactly one file"));
    }
    let directory = usize_at32(zip, end + 16)?;
    if u32_at(zip, directory)? != CENTRAL_HEADER {
        return Err(invalid("bad central directory"));
    }
    let flags = u16_at(zip, directory + 8)?;
    if flags & 0x1 != 0 {
        return Err(invalid("encrypted"));
    }
    let method = u16_at(zip, directory + 10)?;
    let crc = u32_at(zip, directory + 16)?;
    let packed = usize_at32(zip, directory + 20)?;
    let unpacked = usize_at32(zip, directory + 24)?;
    if u32::try_from(packed).ok() == Some(u32::MAX)
        || u32::try_from(unpacked).ok() == Some(u32::MAX)
    {
        return Err(invalid("ZIP64 is not supported"));
    }
    if unpacked > MAX_SIZE {
        return Err(invalid("file too large"));
    }
    let local = usize_at32(zip, directory + 42)?;
    if u32_at(zip, local)? != LOCAL_HEADER {
        return Err(invalid("bad local header"));
    }
    let start =
        local + 30 + usize::from(u16_at(zip, local + 26)?) + usize::from(u16_at(zip, local + 28)?);
    let data = zip
        .get(start..start + packed)
        .ok_or_else(|| invalid("truncated"))?;

    let file = match method {
        0 => data.to_vec(),
        8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, unpacked.max(1))
            .map_err(|_| invalid("corrupt deflate data"))?,
        _ => return Err(invalid("unsupported compression")),
    };
    if file.len() != unpacked {
        return Err(invalid("size does not match"));
    }
    if crc32(&file) != crc {
        return Err(invalid("checksum does not match"));
    }
    Ok(file)
}

/// CRC-32 (IEEE), as zip uses it.
fn crc32(bytes: &[u8]) -> u32 {
    const fn table() -> [u32; 256] {
        let mut table = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            #[allow(clippy::cast_possible_truncation, reason = "i < 256")]
            let mut c = i as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 == 1 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
                k += 1;
            }
            table[i] = c;
            i += 1;
        }
        table
    }
    const TABLE: [u32; 256] = table();
    !bytes.iter().fold(!0u32, |c, &b| {
        TABLE[usize::from(c.to_le_bytes()[0] ^ b)] ^ (c >> 8)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zip of one file, as Garmin builds it: data descriptor, sizes in
    /// the central directory only. Test inputs are small.
    #[allow(clippy::cast_possible_truncation)]
    fn zip(name: &str, content: &[u8], deflate: bool) -> Vec<u8> {
        let data = if deflate {
            miniz_oxide::deflate::compress_to_vec(content, 6)
        } else {
            content.to_vec()
        };
        let method: u16 = if deflate { 8 } else { 0 };
        let crc = crc32(content);
        let (packed, unpacked) = (data.len() as u32, content.len() as u32);
        let mut out = Vec::new();
        // Local header, sizes zero, data-descriptor flag set.
        out.extend(LOCAL_HEADER.to_le_bytes());
        out.extend(20u16.to_le_bytes());
        out.extend(0x8u16.to_le_bytes());
        out.extend(method.to_le_bytes());
        out.extend([0u8; 4]);
        out.extend([0u8; 12]);
        out.extend((name.len() as u16).to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(name.as_bytes());
        out.extend(&data);
        // Data descriptor.
        out.extend(0x0807_4b50u32.to_le_bytes());
        out.extend(crc.to_le_bytes());
        out.extend(packed.to_le_bytes());
        out.extend(unpacked.to_le_bytes());
        // Central directory.
        let directory = out.len() as u32;
        out.extend(CENTRAL_HEADER.to_le_bytes());
        out.extend(20u16.to_le_bytes());
        out.extend(20u16.to_le_bytes());
        out.extend(0x8u16.to_le_bytes());
        out.extend(method.to_le_bytes());
        out.extend([0u8; 4]);
        out.extend(crc.to_le_bytes());
        out.extend(packed.to_le_bytes());
        out.extend(unpacked.to_le_bytes());
        out.extend((name.len() as u16).to_le_bytes());
        out.extend([0u8; 12]);
        out.extend(0u32.to_le_bytes());
        out.extend(name.as_bytes());
        let size = out.len() as u32 - directory;
        // End of central directory.
        out.extend(END_OF_DIRECTORY.to_le_bytes());
        out.extend([0u8; 4]);
        out.extend(1u16.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(size.to_le_bytes());
        out.extend(directory.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out
    }

    const FIT: &[u8] = b"\x0e\x10synthetic FIT content, repeated repeated repeated repeated";

    #[test]
    fn reads_a_deflated_or_stored_single_file() {
        assert_eq!(single_file(&zip("synthetic.fit", FIT, true)).unwrap(), FIT);
        assert_eq!(single_file(&zip("synthetic.fit", FIT, false)).unwrap(), FIT);
    }

    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn damaged_archives_are_refused() {
        let good = zip("synthetic.fit", FIT, true);
        for (what, bytes) in [
            ("empty", Vec::new()),
            ("not a zip", b"definitely not a zip file at all".to_vec()),
            ("truncated", good[..good.len() - 10].to_vec()),
        ] {
            assert!(
                matches!(single_file(&bytes), Err(Error::Archive { .. })),
                "{what}"
            );
        }
        // A flipped byte in the compressed data fails the checksum or the
        // inflate.
        let mut flipped = good.clone();
        flipped[45] ^= 0xFF;
        assert!(matches!(single_file(&flipped), Err(Error::Archive { .. })));
    }
}
