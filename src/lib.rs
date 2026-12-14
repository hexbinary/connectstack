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

pub mod activities;
#[cfg(feature = "fit-unzip")]
mod archive;
mod auth;
pub mod client;
mod cookies;
mod date;
mod decode;
pub mod devices;
mod error;
pub mod exercises;
pub mod guard;
mod hosts;
mod http;
mod identity;
pub mod ids;
pub mod object;
pub mod profile;
mod series;
mod session;
pub mod store;
mod token;
pub mod training;
pub mod wellness;
pub mod workouts;
pub mod write;

pub use client::{AuthStatus, Client, ClientBuilder, LoginStatus, PasswordSource};
pub use date::{Date, DateRange};
pub use error::{Error, StoreError};
pub use guard::{AttemptOutcome, CooldownReason, LoginAttempt, LoginGuard};
pub use identity::AppIdentity;
pub use object::{Fields, Object};
pub use profile::{SocialProfile, UserSettings};
pub use series::Sample;
pub use session::{MfaContinuation, SessionState};
pub use token::TokenSet;
pub use write::{Undo, Written};

// Types from other crates that appear in connectstack's API, re-exported so
// a caller does not have to depend on those crates (and match their
// versions) to use it.
pub use jiff::Timestamp;
pub use secrecy::{ExposeSecret, SecretString};
pub use url::Url;
