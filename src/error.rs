//! The crate's error types.
//!
//! No error carries a response body, a token, a password or a username: any
//! of them can hold personal data or credentials, and errors end up in logs.

use std::time::Duration;

use crate::guard::CooldownReason;

/// Everything that can go wrong talking to Garmin Connect.
///
/// `#[non_exhaustive]` means callers must keep a `_ =>` arm when matching, so
/// adding a variant later is not a breaking change.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// No usable token, and no way to log in without a person: a human has
    /// to run a login. `mfa` is true when an unattended login reached
    /// Garmin's MFA step; a code was sent, and
    /// [`Client::complete_mfa`](crate::Client::complete_mfa) can finish it
    /// for a few minutes.
    #[error("login required (mfa: {mfa})")]
    LoginRequired {
        /// Whether Garmin asked for a one-time code.
        mfa: bool,
    },

    /// Garmin refused the username or password. Never retried.
    #[error("login rejected by Garmin")]
    LoginRejected,

    /// Garmin's front end refused the login before checking the password:
    /// a captcha, an HTTP 403 or a challenge page. Never retried; it usually
    /// means the login looks automated to Garmin (ADR-0001 §3).
    #[error("login blocked by Garmin: {reason}")]
    LoginBlocked {
        /// What came back, e.g. `"captcha required"`.
        reason: &'static str,
    },

    /// A login step did not look the way connectstack expects: Garmin has
    /// probably changed its login.
    #[error("login flow changed at step: {step}")]
    LoginFlowChanged {
        /// Which step, e.g. `"service ticket exchange"`.
        step: &'static str,
    },

    /// The login guard refuses a login until `until`, so repeated attempts
    /// cannot get the account blocked (ADR-0001 §6).
    #[error("login paused until {until} ({reason})")]
    LoginCoolingDown {
        /// When a login will be allowed again.
        until: jiff::Timestamp,
        /// Which rule applies.
        reason: CooldownReason,
    },

    /// Garmin did not accept the one-time code. The pending MFA login is
    /// kept, so a corrected code can be tried.
    #[error("MFA code rejected by Garmin")]
    MfaRejected,

    /// There is no MFA login to complete, or it is too old (Garmin's codes
    /// expire within minutes). Start a new login.
    #[error("no pending MFA login (expired: {expired})")]
    MfaNotPending {
        /// Whether one existed but had expired.
        expired: bool,
    },

    /// The app identity is unusable, e.g. it names no DI client id.
    #[error("invalid app identity: {reason}")]
    InvalidIdentity {
        /// What is wrong with it.
        reason: &'static str,
    },

    /// The HTTP request itself failed (connection, TLS, timeout). The URL is
    /// removed from the error: it can carry a service ticket.
    #[error("HTTP request failed")]
    Http(#[source] reqwest::Error),

    /// The operating system's random number generator failed.
    #[error("random number generator failed")]
    Random,

    /// Garmin is rate limiting this client or account. A 429 on a login is
    /// never retried and pauses logins for 48 hours (ADR-0001 §6).
    #[error("rate limited by Garmin")]
    RateLimited {
        /// How long Garmin asked us to wait, when it said.
        retry_after: Option<Duration>,
    },

    /// A request connectstack refuses to send, e.g. a raw API path that
    /// would leave the API host.
    #[error("invalid request: {reason}")]
    InvalidRequest {
        /// What is wrong with it.
        reason: &'static str,
    },

    /// The [`PasswordSource`](crate::PasswordSource) failed to provide the
    /// password for an unattended login.
    #[error("password source failed")]
    PasswordUnavailable(#[source] Box<dyn std::error::Error + Send + Sync>),

    /// The requested object does not exist, or is not visible to this
    /// account.
    #[error("not found")]
    NotFound,

    /// Garmin reported success for a write, but reading back shows it was
    /// not applied as sent (ADR-0002 §6).
    #[error("write not reflected: expected {expected}, found {found}")]
    NotReflected {
        /// What the write should have produced, summarised.
        expected: String,
        /// What reading back found, summarised.
        found: String,
        /// The write that puts things back as they were before, when there
        /// is one: perform it with [`Client::undo`](crate::Client::undo).
        undo: Option<Box<crate::write::Undo>>,
    },

    /// A downloaded archive is not the single-file zip connectstack
    /// expects (ADR-0002 §8).
    #[error("unexpected archive: {reason}")]
    Archive {
        /// What is wrong with it.
        reason: &'static str,
    },

    /// A response did not have the shape connectstack relies on.
    #[error("unexpected response shape at `{path}`")]
    Decode {
        /// Where in the response decoding failed, e.g. `access_token`.
        path: String,
    },

    /// The session store failed.
    #[error("session store: {0}")]
    Store(#[from] StoreError),

    /// Garmin answered with an HTTP status connectstack does not handle.
    #[error("unexpected HTTP status {status} from Garmin")]
    Upstream {
        /// The HTTP status code.
        status: u16,
    },
}

/// What can go wrong reading, writing or locking a session store.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    /// A filesystem operation failed.
    #[error("I/O error")]
    Io(#[from] std::io::Error),

    /// The stored data could not be read as a session. The parser's own
    /// message is left out: it can quote the stored values.
    #[error("stored session is unreadable")]
    Corrupt,

    /// A custom store's own error.
    #[error("store backend error")]
    Backend(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl From<reqwest::Error> for Error {
    fn from(err: reqwest::Error) -> Self {
        Self::Http(err.without_url())
    }
}
