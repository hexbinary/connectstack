//! Unofficial client for the Garmin Connect API: own data only.
//!
//! **Not affiliated with, endorsed by or supported by Garmin.** Garmin has
//! no public API for an individual's data; this talks to the same private
//! endpoints as the Garmin Connect apps, and can break whenever they
//! change.
//!
//! Start with [`Client`]. Logging in is the part that matters most: see
//! `docs/adr/0001-http-login-and-token-lifecycle.md` for how connectstack
//! refreshes tokens, logs in again by itself, and never risks getting the
//! account blocked.

mod auth;
pub mod client;
mod cookies;
mod decode;
mod error;
pub mod guard;
mod hosts;
mod http;
mod identity;
mod session;
pub mod store;
mod token;

pub use client::{AuthStatus, Client, ClientBuilder, LoginStatus, PasswordSource};
pub use error::{Error, StoreError};
pub use guard::{AttemptOutcome, CooldownReason, LoginAttempt, LoginGuard};
pub use identity::AppIdentity;
pub use session::{MfaContinuation, SessionState};
pub use token::TokenSet;

// Types from other crates that appear in connectstack's API, re-exported so
// a caller does not have to depend on those crates (and match their
// versions) to use it.
pub use jiff::Timestamp;
pub use secrecy::{ExposeSecret, SecretString};
pub use url::Url;
