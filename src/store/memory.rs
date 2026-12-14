use std::sync::{Arc, Mutex, PoisonError};

use super::{BoxFuture, StoreGuard, TokenStore};
use crate::{SessionState, StoreError};

/// Keeps the session in memory only; it is gone when the process exits.
///
/// For tests and short scripts. Cloning shares the same storage and lock.
/// The login guard's record goes with it, so a program that uses this and
/// runs repeatedly has no guard across runs: use a persistent store there.
#[derive(Debug, Clone, Default)]
pub struct MemoryStore {
    state: Arc<Mutex<SessionState>>,
    lock: Arc<tokio::sync::Mutex<()>>,
}

impl MemoryStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A store already holding `state`.
    #[must_use]
    pub fn with_state(state: SessionState) -> Self {
        let store = Self::default();
        *store.slot() = state;
        store
    }

    /// The state slot. The std mutex is held only for a copy in or out,
    /// never across an `.await`. A panic while holding it cannot leave a
    /// half-written state, so a poisoned lock is safe to keep using.
    fn slot(&self) -> std::sync::MutexGuard<'_, SessionState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl TokenStore for MemoryStore {
    fn load(&self) -> BoxFuture<'_, Result<SessionState, StoreError>> {
        Box::pin(async move { Ok(self.slot().clone()) })
    }

    fn save<'a>(&'a self, state: &'a SessionState) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(async move {
            *self.slot() = state.clone();
            Ok(())
        })
    }

    fn lock(&self) -> BoxFuture<'_, Result<StoreGuard, StoreError>> {
        Box::pin(async move {
            // `lock_owned` returns a guard that owns its `Arc`, so it can
            // outlive `&self` inside the `StoreGuard`.
            let held = Arc::clone(&self.lock).lock_owned().await;
            Ok(StoreGuard::new(held))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use secrecy::ExposeSecret as _;

    use super::*;

    #[tokio::test]
    async fn starts_empty_then_keeps_what_it_is_given() {
        let store = MemoryStore::new();
        assert!(store.load().await.unwrap().tokens.is_none());
        store.save(&crate::session::synthetic()).await.unwrap();
        let loaded = store.clone().load().await.unwrap();
        assert_eq!(
            loaded.tokens.unwrap().access_token.expose_secret(),
            "synthetic-access"
        );
    }

    #[tokio::test]
    async fn the_lock_is_exclusive_until_dropped() {
        let store = MemoryStore::new();
        let first = store.lock().await.unwrap();
        let waiting = tokio::time::timeout(Duration::from_millis(50), store.lock()).await;
        assert!(
            waiting.is_err(),
            "second lock granted while the first was held"
        );
        drop(first);
        tokio::time::timeout(Duration::from_secs(1), store.lock())
            .await
            .expect("lock not granted after release")
            .unwrap();
    }
}
