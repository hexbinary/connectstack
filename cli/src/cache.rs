//! A local cache of results (ADR-0004 §8): the account's own data, never a
//! token or password, in an owner-only directory. File names are hashes of
//! the account and the request, so they reveal neither.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use connectstack::Timestamp;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::fail::CliError;
use crate::paths::{self, Paths};

/// Most entries kept; the oldest go first.
const MAX_ENTRIES: usize = 2_000;

/// How long a result stays fresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ttl {
    /// Not cached.
    Never,
    /// This many seconds.
    Secs(i64),
    /// Until evicted: data that never changes.
    Forever,
}

pub(crate) const MINUTES_5: Ttl = Ttl::Secs(5 * 60);
pub(crate) const HOUR: Ttl = Ttl::Secs(60 * 60);
pub(crate) const DAY: Ttl = Ttl::Secs(24 * 60 * 60);
pub(crate) const WEEK: Ttl = Ttl::Secs(7 * 24 * 60 * 60);

pub(crate) struct Cache {
    dir: PathBuf,
    account: String,
    fresh: bool,
}

impl Cache {
    pub(crate) fn new(paths: &Paths, username: &str, fresh: bool) -> Self {
        Self {
            dir: paths.cache_dir.clone(),
            account: username.to_owned(),
            fresh,
        }
    }

    /// The cached result for `key`, if fresh; otherwise `fetch`'s, stored.
    /// Returns when the result was fetched, if it came from the cache.
    pub(crate) async fn get_or<T, F>(
        &self,
        key: &str,
        ttl: Ttl,
        fetch: F,
    ) -> Result<(T, Option<Timestamp>), CliError>
    where
        T: Serialize + DeserializeOwned,
        F: Future<Output = Result<T, connectstack::Error>>,
    {
        let path = self.path(key);
        if ttl != Ttl::Never
            && !self.fresh
            && let Some((value, at)) = read::<T>(&path, ttl)
        {
            return Ok((value, Some(at)));
        }
        let value = fetch.await?;
        if ttl != Ttl::Never {
            // A cache that cannot be written is no reason to fail.
            let _ = self.store(&path, &value);
        }
        Ok((value, None))
    }

    fn path(&self, key: &str) -> PathBuf {
        let digest = Sha256::digest(format!("{}\0{key}", self.account).as_bytes());
        let name = digest.iter().fold(String::new(), |mut name, b| {
            let _ = write!(name, "{b:02x}");
            name
        });
        self.dir.join(format!("{name}.json"))
    }

    fn store<T: Serialize>(&self, path: &Path, value: &T) -> Result<(), CliError> {
        let entry = json!({ "cached_at": Timestamp::now().to_string(), "value": value });
        paths::write_private(path, entry.to_string().as_bytes())
            .map_err(|err| CliError::local("writing the cache", &err))?;
        evict(&self.dir);
        Ok(())
    }
}

fn read<T: DeserializeOwned>(path: &Path, ttl: Ttl) -> Option<(T, Timestamp)> {
    let text = std::fs::read_to_string(path).ok()?;
    let entry: Value = serde_json::from_str(&text).ok()?;
    let at: Timestamp = entry["cached_at"].as_str()?.parse().ok()?;
    if let Ttl::Secs(secs) = ttl
        && Timestamp::now().as_second() - at.as_second() >= secs
    {
        return None;
    }
    let value = serde_json::from_value(entry.get("value")?.clone()).ok()?;
    Some((value, at))
}

/// The cache's entries with their modification times.
fn entries(dir: &Path) -> Vec<(PathBuf, SystemTime, u64)> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some((e.path(), meta.modified().ok()?, meta.len()))
        })
        .collect()
}

fn evict(dir: &Path) {
    let mut all = entries(dir);
    if all.len() <= MAX_ENTRIES {
        return;
    }
    all.sort_by_key(|(_, at, _)| *at);
    for (path, _, _) in all.iter().take(all.len() - MAX_ENTRIES) {
        let _ = std::fs::remove_file(path);
    }
}

/// `cache status`: how many entries, how big, how old.
pub(crate) fn status(paths: &Paths) -> Value {
    let all = entries(&paths.cache_dir);
    let now = SystemTime::now();
    let age = |at: &SystemTime| now.duration_since(*at).map(|d| d.as_secs()).ok();
    json!({
        "entries": all.len(),
        "bytes": all.iter().map(|(_, _, n)| n).sum::<u64>(),
        "oldest_age_s": all.iter().filter_map(|(_, at, _)| age(at)).max(),
        "newest_age_s": all.iter().filter_map(|(_, at, _)| age(at)).min(),
    })
}

/// Empties the cache; how many entries went.
pub(crate) fn clear(paths: &Paths) -> std::io::Result<usize> {
    let all = entries(&paths.cache_dir);
    for (path, _, _) in &all {
        paths::remove_if_present(path)?;
    }
    Ok(all.len())
}
