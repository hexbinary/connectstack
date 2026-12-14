//! What a session store keeps (ADR-0001 §4, §6, §7): the tokens, the last
//! password attempt for the login guard, and a pending MFA login.

use std::fmt;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::guard::LoginAttempt;
use crate::{StoreError, TokenSet};

/// How long a pending MFA login is kept. Garmin's codes expire within
/// minutes.
pub(crate) const MFA_LIFETIME: Duration = Duration::from_secs(10 * 60);

/// A login waiting for its one-time code: the SSO session it belongs to.
///
/// Holds Garmin's session cookies, which are secrets: `{:?}` shows only the
/// method and when it started.
#[derive(Clone)]
pub struct MfaContinuation {
    method: String,
    created_at: Timestamp,
    cookies: Vec<(String, SecretString)>,
}

impl MfaContinuation {
    pub(crate) fn new(
        method: String,
        created_at: Timestamp,
        cookies: Vec<(String, SecretString)>,
    ) -> Self {
        Self {
            method,
            created_at,
            cookies,
        }
    }

    /// Where Garmin sent the code, as Garmin names it (e.g. `"email"`).
    #[must_use]
    pub fn method(&self) -> &str {
        &self.method
    }

    /// When the login that asked for the code was sent.
    #[must_use]
    pub fn created_at(&self) -> Timestamp {
        self.created_at
    }

    pub(crate) fn cookies(&self) -> &[(String, SecretString)] {
        &self.cookies
    }

    /// Whether it is too old to complete at `now`.
    pub(crate) fn expired(&self, now: Timestamp) -> bool {
        SignedDuration::try_from(MFA_LIFETIME)
            .ok()
            .and_then(|life| self.created_at.checked_add(life).ok())
            .is_none_or(|until| now >= until)
    }
}

impl fmt::Debug for MfaContinuation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MfaContinuation")
            .field("method", &self.method)
            .field("created_at", &self.created_at)
            .finish_non_exhaustive()
    }
}

/// Everything a [`TokenStore`](crate::store::TokenStore) keeps for one
/// account.
///
/// A custom store does not need to know its parts: it keeps the bytes of
/// [`SessionState::to_json`] and gives them back to
/// [`SessionState::from_json`]. Those bytes hold working credentials.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct SessionState {
    /// The tokens, once logged in.
    pub tokens: Option<TokenSet>,
    /// The last password attempt, which the login guard reads. Kept through
    /// a logout, so logging out and in again cannot bypass the guard.
    pub last_login: Option<LoginAttempt>,
    /// A login waiting for its one-time code.
    pub mfa: Option<MfaContinuation>,
}

/// Lets a later release change the layout and still read old data.
const VERSION: u32 = 1;

#[derive(Serialize)]
struct StoredOut<'a> {
    version: u32,
    tokens: Option<TokensOut<'a>>,
    last_login: Option<LoginAttempt>,
    mfa: Option<MfaOut<'a>>,
}

#[derive(Serialize)]
struct TokensOut<'a> {
    access_token: &'a str,
    refresh_token: &'a str,
    client_id: &'a str,
    expires_at: Timestamp,
}

#[derive(Serialize)]
struct MfaOut<'a> {
    method: &'a str,
    created_at: Timestamp,
    cookies: Vec<(&'a str, &'a str)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredIn {
    version: u32,
    tokens: Option<TokensIn>,
    last_login: Option<LoginAttempt>,
    mfa: Option<MfaIn>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TokensIn {
    access_token: String,
    refresh_token: String,
    client_id: String,
    expires_at: Timestamp,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MfaIn {
    method: String,
    created_at: Timestamp,
    cookies: Vec<(String, String)>,
}

impl SessionState {
    /// The state as JSON, in a buffer wiped when dropped.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] if it cannot be serialized (it always can).
    pub fn to_json(&self) -> Result<Zeroizing<Vec<u8>>, StoreError> {
        let stored = StoredOut {
            version: VERSION,
            tokens: self.tokens.as_ref().map(|t| TokensOut {
                access_token: t.access_token.expose_secret(),
                refresh_token: t.refresh_token.expose_secret(),
                client_id: &t.client_id,
                expires_at: t.expires_at,
            }),
            last_login: self.last_login,
            mfa: self.mfa.as_ref().map(|m| MfaOut {
                method: &m.method,
                created_at: m.created_at,
                cookies: m
                    .cookies
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.expose_secret()))
                    .collect(),
            }),
        };
        serde_json::to_vec_pretty(&stored)
            .map(Zeroizing::new)
            .map_err(|_| StoreError::Corrupt)
    }

    /// The state from [`SessionState::to_json`]'s bytes.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] if the bytes are not a stored state. Nothing
    /// of their contents is repeated in the error.
    pub fn from_json(json: &[u8]) -> Result<Self, StoreError> {
        let stored: StoredIn = serde_json::from_slice(json).map_err(|_| StoreError::Corrupt)?;
        if stored.version != VERSION {
            return Err(StoreError::Corrupt);
        }
        Ok(Self {
            tokens: stored.tokens.map(|t| TokenSet {
                access_token: SecretString::from(t.access_token),
                refresh_token: SecretString::from(t.refresh_token),
                client_id: t.client_id,
                expires_at: t.expires_at,
            }),
            last_login: stored.last_login,
            mfa: stored.mfa.map(|m| MfaContinuation {
                method: m.method,
                created_at: m.created_at,
                cookies: m
                    .cookies
                    .into_iter()
                    .map(|(name, value)| (name, SecretString::from(value)))
                    .collect(),
            }),
        })
    }
}

/// A state holding synthetic values in every part, for store tests.
#[cfg(test)]
pub(crate) fn synthetic() -> SessionState {
    use crate::guard::AttemptOutcome;
    let at = Timestamp::from_second(1_800_000_000).unwrap();
    SessionState {
        tokens: Some(TokenSet::new(
            SecretString::from("synthetic-access"),
            SecretString::from("synthetic-refresh"),
            "synthetic-client",
            at,
        )),
        last_login: Some(LoginAttempt::new(at, AttemptOutcome::Succeeded)),
        mfa: Some(MfaContinuation::new(
            "email".to_owned(),
            at,
            vec![("SESSION".to_owned(), SecretString::from("synthetic-cookie"))],
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_part() {
        let state = synthetic();
        let again = SessionState::from_json(&state.to_json().unwrap()).unwrap();
        let tokens = again.tokens.unwrap();
        assert_eq!(tokens.access_token.expose_secret(), "synthetic-access");
        assert_eq!(tokens.refresh_token.expose_secret(), "synthetic-refresh");
        assert_eq!(tokens.client_id, "synthetic-client");
        assert_eq!(again.last_login, state.last_login);
        let mfa = again.mfa.unwrap();
        assert_eq!(mfa.method(), "email");
        assert_eq!(mfa.cookies()[0].1.expose_secret(), "synthetic-cookie");
    }

    #[test]
    fn an_empty_state_round_trips() {
        let again = SessionState::from_json(&SessionState::default().to_json().unwrap()).unwrap();
        assert!(again.tokens.is_none() && again.last_login.is_none() && again.mfa.is_none());
    }

    #[test]
    fn other_contents_are_corrupt() {
        for json in [
            &b"not json"[..],
            br#"{"version": 2, "tokens": null, "last_login": null, "mfa": null}"#,
            br#"{"version": 1, "tokens": {"access_token": 1}}"#,
        ] {
            assert!(matches!(
                SessionState::from_json(json),
                Err(StoreError::Corrupt)
            ));
        }
    }

    #[test]
    fn debug_shows_no_secret() {
        let shown = format!("{:?}", synthetic());
        for secret in ["synthetic-access", "synthetic-refresh", "synthetic-cookie"] {
            assert!(!shown.contains(secret), "{shown}");
        }
    }

    #[test]
    fn a_continuation_expires_after_ten_minutes() {
        let mfa = synthetic().mfa.unwrap();
        let start = mfa.created_at();
        assert!(!mfa.expired(start));
        assert!(!mfa.expired(start + SignedDuration::from_mins(9)));
        assert!(mfa.expired(start + SignedDuration::from_mins(10)));
    }
}
