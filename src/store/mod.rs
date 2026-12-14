//! Where a client keeps its session between runs (ADR-0001 §4).
//!
//! The client owns the session's lifecycle: it loads the state on first
//! use, and saves it, under the store's lock, after every refresh, login
//! attempt and MFA step. A store only has to keep what it is given and
//! provide a lock. Adapted from spinstack's stores, with one difference:
//! the whole [`SessionState`] is kept together, so the login guard's record
//! is as safe as the tokens and is never out of step with them.

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use crate::{SessionState, StoreError};

#[cfg(feature = "encrypted-file")]
mod encrypted;
mod file;
#[cfg(all(feature = "keychain-macos", target_os = "macos"))]
mod keychain;
mod memory;

#[cfg(feature = "encrypted-file")]
pub use encrypted::{EncryptedFileStore, EncryptedPassword, EncryptionKey};
pub use file::FileStore;
#[cfg(all(feature = "keychain-macos", target_os = "macos"))]
pub use keychain::{KeychainError, KeychainPassword, KeychainStore};
pub use memory::MemoryStore;

/// A future that is boxed, so it can be returned from a trait method used
/// through `dyn TokenStore`.
///
/// Why not `async fn` in the trait? Rust supports it, but such a trait cannot
/// be used as `dyn TokenStore`: each implementation's future is a different
/// type, and `dyn` needs one. Boxing gives every implementation the same
/// return type, at the cost of one allocation per call: nothing next to a
/// file write or a network round trip.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Storage for one account's [`SessionState`].
///
/// Implement this for storage connectstack does not provide (an encrypted
/// database table, a secrets manager): keep the bytes of
/// [`SessionState::to_json`]. Write each method as
/// `Box::pin(async move { ... })`.
pub trait TokenStore: Send + Sync {
    /// The stored state; an empty state if nothing has been stored yet.
    fn load(&self) -> BoxFuture<'_, Result<SessionState, StoreError>>;

    /// Replaces the stored state.
    ///
    /// When this returns `Ok`, the state must survive the process exiting:
    /// Garmin may already have retired the previous refresh token, and the
    /// login guard relies on every attempt being on record.
    fn save<'a>(&'a self, state: &'a SessionState) -> BoxFuture<'a, Result<(), StoreError>>;

    /// Waits for, then takes, the store's exclusive lock; it is released
    /// when the [`StoreGuard`] is dropped.
    ///
    /// The client holds it from reading the state, through a refresh or a
    /// login, to saving the result, so two processes sharing a store never
    /// both spend the same one-time refresh token, nor both log in.
    fn lock(&self) -> BoxFuture<'_, Result<StoreGuard, StoreError>>;
}

/// Proof that a store's lock is held. Dropping it releases the lock.
///
/// It holds whatever the store uses as a lock (a mutex guard, an open locked
/// file); its contents are private to the store.
pub struct StoreGuard {
    _held: Box<dyn Send>,
}

impl StoreGuard {
    /// Wraps `held`, which releases the lock when dropped.
    pub fn new(held: impl Send + 'static) -> Self {
        Self {
            _held: Box::new(held),
        }
    }
}

impl fmt::Debug for StoreGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StoreGuard")
    }
}
