use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use zeroize::Zeroizing;

use super::{BoxFuture, StoreGuard, TokenStore};
use crate::{SessionState, StoreError};

/// Keeps the session in one JSON file, readable only by its owner.
///
/// - **Permissions:** created with mode `0600` on Unix.
/// - **Crash safety:** a save writes a temporary file in the same directory,
///   flushes it to disk, then renames it over the old file. A crash leaves
///   either the old state or the new one, never half a file.
/// - **Locking:** [`TokenStore::lock`] takes an OS lock on a sibling file,
///   `<name>.lock`, so separate processes sharing the file take turns.
///   Machines sharing a network filesystem are not supported.
/// - **No password, ever.** The file holds tokens, the login guard's record
///   and a pending MFA login; never a password.
///
/// The file holds working credentials in plain text, protected by its
/// permissions. Where that is not good enough, use the encrypted-file or
/// Keychain store.
#[derive(Debug, Clone)]
pub struct FileStore {
    path: PathBuf,
}

impl FileStore {
    /// A store kept at `path`. Nothing is touched until the first load or
    /// save; the parent directory is created on save if missing.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Where the session is kept.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Runs blocking filesystem work on tokio's blocking thread pool, so it does
/// not stall the async tasks sharing this thread.
pub(super) async fn blocking<T, F>(work: F) -> Result<T, StoreError>
where
    F: FnOnce() -> Result<T, StoreError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|join| StoreError::Io(io::Error::other(join)))?
}

impl TokenStore for FileStore {
    fn load(&self) -> BoxFuture<'_, Result<SessionState, StoreError>> {
        let path = self.path.clone();
        Box::pin(blocking(move || {
            read_if_present(&path)?.map_or_else(
                || Ok(SessionState::default()),
                |bytes| SessionState::from_json(&bytes),
            )
        }))
    }

    fn save<'a>(&'a self, state: &'a SessionState) -> BoxFuture<'a, Result<(), StoreError>> {
        let path = self.path.clone();
        Box::pin(async move {
            // Serialize here, borrowing the secrets; only the JSON bytes
            // cross to the blocking thread, and they are wiped when dropped.
            let json = state.to_json()?;
            blocking(move || write_atomically(&path, &json)).await
        })
    }

    fn lock(&self) -> BoxFuture<'_, Result<StoreGuard, StoreError>> {
        let path = sibling(&self.path, ".lock");
        Box::pin(blocking(move || lock_file(&path)))
    }
}

/// Takes an OS lock on the file at `path`, creating it if needed. Dropping
/// the guard releases it.
pub(super) fn lock_file(path: &Path) -> Result<StoreGuard, StoreError> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let file = owner_only()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    // Blocks until no other handle holds the lock. Dropping `file` (inside
    // the guard) releases it.
    file.lock()?;
    Ok(StoreGuard::new(file))
}

/// The file's bytes, wiped on drop, or `None` if there is no file.
pub(super) fn read_if_present(path: &Path) -> Result<Option<Zeroizing<Vec<u8>>>, StoreError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// `<path><suffix>`, next to the session file.
pub(super) fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// A temporary name in the same directory, unique per process and save, so
/// the rename stays on one filesystem and two saves never share a file.
fn temp_path(path: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    sibling(
        path,
        &format!(
            ".tmp.{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ),
    )
}

pub(super) fn write_atomically(path: &Path, contents: &[u8]) -> Result<(), StoreError> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    if let Some(dir) = dir {
        fs::create_dir_all(dir)?;
    }
    let tmp = temp_path(path);
    let written = (|| -> io::Result<()> {
        let mut file = owner_only().write(true).create_new(true).open(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if let Err(e) = written {
        // Best effort: the temporary file may not exist.
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    // Flush the directory entry too, so the rename itself survives a crash.
    #[cfg(unix)]
    if let Some(dir) = dir {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}

/// Open options that create files readable and writable by the owner only.
fn owner_only() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use secrecy::ExposeSecret as _;

    use super::*;

    #[tokio::test]
    async fn a_missing_file_is_an_empty_session() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("session.json"));
        let state = store.load().await.unwrap();
        assert!(state.tokens.is_none() && state.last_login.is_none());
    }

    #[tokio::test]
    async fn save_then_load_round_trips_without_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("nested/session.json"));
        store.save(&SessionState::default()).await.unwrap();
        store.save(&crate::session::synthetic()).await.unwrap();

        let loaded = store.load().await.unwrap();
        assert_eq!(
            loaded.tokens.unwrap().access_token.expose_secret(),
            "synthetic-access"
        );
        assert!(loaded.last_login.is_some() && loaded.mfa.is_some());

        let names: Vec<_> = fs::read_dir(dir.path().join("nested"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["session.json"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_file_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("session.json"));
        store.save(&crate::session::synthetic()).await.unwrap();
        let mode = fs::metadata(store.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[tokio::test]
    async fn unreadable_contents_are_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("session.json"));
        fs::write(store.path(), "not json").unwrap();
        assert!(matches!(store.load().await, Err(StoreError::Corrupt)));
    }

    #[tokio::test]
    async fn the_lock_is_exclusive_across_handles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        // Two stores on one path stand in for two processes: each lock opens
        // its own file handle, and OS file locks are per handle.
        let one = FileStore::new(&path);
        let two = FileStore::new(&path);

        let held = one.lock().await.unwrap();
        let waiting = tokio::time::timeout(Duration::from_millis(100), two.lock()).await;
        assert!(
            waiting.is_err(),
            "second lock granted while the first was held"
        );
        drop(held);
        tokio::time::timeout(Duration::from_secs(5), two.lock())
            .await
            .expect("lock not granted after release")
            .unwrap();
    }
}
