//! The DI OAuth 2 token set a logged-in client holds.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use jiff::{SignedDuration, Timestamp};
use secrecy::{ExposeSecret as _, SecretString};
use serde::Deserialize;
use zeroize::Zeroizing;

use crate::Error;

/// An access token, the refresh token that renews it, the DI client id
/// they belong to, and when the access token expires.
///
/// The tokens are [`SecretString`]s: `{:?}` prints `[REDACTED]`, and the
/// memory is wiped when they are dropped. Reading one takes an explicit
/// [`ExposeSecret::expose_secret`](secrecy::ExposeSecret::expose_secret)
/// call, which is easy to spot in review.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct TokenSet {
    /// Sent as `Authorization: Bearer` on every API request.
    pub access_token: SecretString,
    /// Exchanged for a new token set. Garmin rotates it: after a refresh,
    /// only the new one works.
    pub refresh_token: SecretString,
    /// The DI client id the tokens were issued to; refreshes must use it.
    pub client_id: String,
    /// When `access_token` stops working.
    pub expires_at: Timestamp,
}

impl TokenSet {
    /// A token set from its parts, e.g. for a custom store or a test.
    #[must_use]
    pub fn new(
        access_token: SecretString,
        refresh_token: SecretString,
        client_id: impl Into<String>,
        expires_at: Timestamp,
    ) -> Self {
        Self {
            access_token,
            refresh_token,
            client_id: client_id.into(),
            expires_at,
        }
    }

    /// Whether the access token expires within `margin` of `now`, and so
    /// should be refreshed before use.
    ///
    /// `now` is a parameter, not read from the clock here, so tests can pick
    /// it.
    #[must_use]
    pub fn expires_within(&self, now: Timestamp, margin: Duration) -> bool {
        // A margin too large to add to `now` means "everything is expiring".
        match SignedDuration::try_from(margin)
            .ok()
            .and_then(|m| now.checked_add(m).ok())
        {
            Some(deadline) => self.expires_at <= deadline,
            None => true,
        }
    }

    /// The token set in a DI token endpoint's answer, issued at `now`.
    ///
    /// The expiry and client id come from the access token's own claims
    /// (a JWT, read without checking its signature: it is our own token,
    /// used only to schedule a refresh), falling back to `expires_in` and
    /// `client_id`. A refresh answer may leave out the refresh token, in
    /// which case `previous_refresh` stays in use.
    pub(crate) fn from_token_response(
        body: &[u8],
        client_id: &str,
        previous_refresh: Option<&SecretString>,
        now: Timestamp,
    ) -> Result<Self, Error> {
        #[derive(Deserialize)]
        struct Answer {
            access_token: String,
            refresh_token: Option<String>,
            expires_in: Option<i64>,
        }
        let answer: Answer = crate::decode::json(body)?;
        let access_token = SecretString::from(answer.access_token);
        let claims = Claims::of(access_token.expose_secret());

        let expires_at = claims
            .as_ref()
            .and_then(|c| c.exp)
            .and_then(|exp| Timestamp::from_second(exp).ok())
            .or_else(|| {
                answer
                    .expires_in
                    .and_then(|s| now.checked_add(SignedDuration::from_secs(s)).ok())
            })
            .ok_or_else(|| Error::Decode {
                path: "access_token.exp".to_owned(),
            })?;
        let refresh_token = answer
            .refresh_token
            .map(SecretString::from)
            .or_else(|| previous_refresh.cloned())
            .ok_or_else(|| Error::Decode {
                path: "refresh_token".to_owned(),
            })?;
        let client_id = claims
            .and_then(|c| c.client_id)
            .unwrap_or_else(|| client_id.to_owned());
        Ok(Self {
            access_token,
            refresh_token,
            client_id,
            expires_at,
        })
    }
}

/// The claims of the access token that connectstack reads.
#[derive(Deserialize)]
struct Claims {
    exp: Option<i64>,
    client_id: Option<String>,
}

/// base64url, with or without padding: JWTs leave it out, but nothing is
/// gained by refusing it.
const JWT_BASE64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

impl Claims {
    /// The claims of `jwt`, or `None` if it is not a JWT with a JSON
    /// payload.
    fn of(jwt: &str) -> Option<Self> {
        let payload = jwt.split('.').nth(1)?;
        let bytes = Zeroizing::new(JWT_BASE64.decode(payload).ok()?);
        serde_json::from_slice(&bytes).ok()
    }
}

/// A JWT-shaped token with the given claims and no real signature, for
/// tests.
#[cfg(test)]
pub(crate) fn synthetic_jwt(exp: i64, client_id: &str) -> String {
    let encode = |json: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json);
    format!(
        "{}.{}.synthetic-signature",
        encode(r#"{"alg":"none"}"#),
        encode(&format!(r#"{{"exp":{exp},"client_id":"{client_id}"}}"#))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(expires_at: Timestamp) -> TokenSet {
        TokenSet::new(
            SecretString::from("synthetic-access"),
            SecretString::from("synthetic-refresh"),
            "synthetic-client",
            expires_at,
        )
    }

    const NOW: i64 = 1_800_000_000;

    fn now() -> Timestamp {
        Timestamp::from_second(NOW).unwrap()
    }

    #[test]
    fn expiry_respects_the_margin() {
        let set = tokens(Timestamp::from_second(NOW + 600).unwrap());
        assert!(!set.expires_within(now(), Duration::from_secs(300)));
        assert!(set.expires_within(now(), Duration::from_secs(600)));
        assert!(set.expires_within(now(), Duration::MAX));
    }

    #[test]
    fn debug_never_shows_the_tokens() {
        let shown = format!("{:?}", tokens(Timestamp::UNIX_EPOCH));
        assert!(!shown.contains("synthetic-access"), "{shown}");
        assert!(!shown.contains("synthetic-refresh"), "{shown}");
        assert!(shown.contains("REDACTED"), "{shown}");
    }

    #[test]
    fn expiry_and_client_id_come_from_the_jwt() {
        let jwt = synthetic_jwt(NOW + 3600, "claimed-client");
        let body = format!(r#"{{"access_token":"{jwt}","refresh_token":"r","expires_in":5}}"#);
        let set =
            TokenSet::from_token_response(body.as_bytes(), "asked-client", None, now()).unwrap();
        assert_eq!(set.expires_at.as_second(), NOW + 3600);
        assert_eq!(set.client_id, "claimed-client");
        assert_eq!(set.refresh_token.expose_secret(), "r");
    }

    #[test]
    fn without_a_jwt_expires_in_and_the_asked_client_apply() {
        let body = br#"{"access_token":"opaque","refresh_token":"r","expires_in":100}"#;
        let set = TokenSet::from_token_response(body, "asked-client", None, now()).unwrap();
        assert_eq!(set.expires_at.as_second(), NOW + 100);
        assert_eq!(set.client_id, "asked-client");
    }

    #[test]
    fn a_missing_refresh_token_keeps_the_previous_one() {
        let body = br#"{"access_token":"opaque","expires_in":100}"#;
        let previous = SecretString::from("old-refresh");
        let set = TokenSet::from_token_response(body, "c", Some(&previous), now()).unwrap();
        assert_eq!(set.refresh_token.expose_secret(), "old-refresh");
        let err = TokenSet::from_token_response(body, "c", None, now()).unwrap_err();
        assert!(matches!(err, Error::Decode { ref path } if path == "refresh_token"));
    }

    #[test]
    fn no_expiry_at_all_is_a_decode_error() {
        let err = TokenSet::from_token_response(
            br#"{"access_token":"opaque","refresh_token":"r"}"#,
            "c",
            None,
            now(),
        )
        .unwrap_err();
        assert!(matches!(err, Error::Decode { ref path } if path == "access_token.exp"));
    }
}
