//! The app identity the caller supplies (ADR-0001 §10).
//!
//! Garmin's login and API expect the identifiers of Garmin's own apps: an
//! SSO client id and service URL, DI OAuth 2 client ids, user agents and a
//! few headers. connectstack ships none of them. `docs/app-identity.md`
//! says where to find each one.

use std::collections::BTreeMap;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, USER_AGENT};
use serde::Deserialize;
use url::Url;

use crate::Error;

/// What connectstack presents itself as to Garmin's login and API.
///
/// Build one with [`AppIdentity::new`], or read the JSON file the CLI and
/// the examples use with [`AppIdentity::from_json`]:
///
/// ```json
/// {
///   "sso_client_id": "<SSO client id>",
///   "service_url": "https://<service URL>",
///   "di_client_ids": ["<DI client id>", "<an older one>"],
///   "login_user_agent": "<User-Agent for the login>",
///   "api_user_agent": "<User-Agent for the API>",
///   "api_headers": { "<Header-Name>": "<value>" }
/// }
/// ```
///
/// None of these is a secret; the type prints in full with `{:?}`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppIdentity {
    sso_client_id: String,
    service_url: Url,
    di_client_ids: Vec<String>,
    login_user_agent: String,
    api_user_agent: String,
    #[serde(default)]
    api_headers: BTreeMap<String, String>,
}

impl AppIdentity {
    /// An identity from its parts.
    ///
    /// - `sso_client_id`, `service_url`: the app's SSO client id and the
    ///   service its login is for.
    /// - `di_client_ids`: DI OAuth 2 client ids, tried in order when the
    ///   login's service ticket is exchanged for tokens.
    /// - `login_user_agent`: sent with the login and the MFA step.
    /// - `api_user_agent`: sent with token requests and API calls.
    pub fn new(
        sso_client_id: impl Into<String>,
        service_url: Url,
        di_client_ids: impl IntoIterator<Item = impl Into<String>>,
        login_user_agent: impl Into<String>,
        api_user_agent: impl Into<String>,
    ) -> Self {
        Self {
            sso_client_id: sso_client_id.into(),
            service_url,
            di_client_ids: di_client_ids.into_iter().map(Into::into).collect(),
            login_user_agent: login_user_agent.into(),
            api_user_agent: api_user_agent.into(),
            api_headers: BTreeMap::new(),
        }
    }

    /// Adds a header sent with token requests and API calls, e.g. the app's
    /// version headers.
    #[must_use]
    pub fn with_api_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.api_headers.insert(name.into(), value.into());
        self
    }

    /// An identity from its JSON file (see the type's docs).
    ///
    /// # Errors
    ///
    /// [`Error::Decode`] naming the field that is missing or wrong;
    /// [`Error::InvalidIdentity`] if a value is unusable.
    pub fn from_json(json: &[u8]) -> Result<Self, Error> {
        let identity: Self = crate::decode::json(json)?;
        identity.validate()?;
        Ok(identity)
    }

    pub(crate) fn sso_client_id(&self) -> &str {
        &self.sso_client_id
    }

    pub(crate) fn service_url(&self) -> &Url {
        &self.service_url
    }

    pub(crate) fn di_client_ids(&self) -> &[String] {
        &self.di_client_ids
    }

    pub(crate) fn login_user_agent(&self) -> &str {
        &self.login_user_agent
    }

    /// Checks what can be checked without Garmin.
    pub(crate) fn validate(&self) -> Result<(), Error> {
        let invalid = |reason| Err(Error::InvalidIdentity { reason });
        if self.sso_client_id.trim().is_empty() {
            return invalid("sso_client_id is empty");
        }
        if self.di_client_ids.iter().all(|id| id.trim().is_empty()) {
            return invalid("di_client_ids names no client id");
        }
        if HeaderValue::from_str(&self.login_user_agent).is_err() {
            return invalid("login_user_agent is not a valid header value");
        }
        self.api_headers().map(|_| ())
    }

    /// The headers sent with token requests and API calls: the API
    /// User-Agent and the extra headers.
    pub(crate) fn api_headers(&self) -> Result<HeaderMap, Error> {
        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_str(&self.api_user_agent).map_err(|_| Error::InvalidIdentity {
                reason: "api_user_agent is not a valid header value",
            })?,
        );
        for (name, value) in &self.api_headers {
            let name =
                HeaderName::from_bytes(name.as_bytes()).map_err(|_| Error::InvalidIdentity {
                    reason: "an api_headers name is not a valid header name",
                })?;
            let value = HeaderValue::from_str(value).map_err(|_| Error::InvalidIdentity {
                reason: "an api_headers value is not a valid header value",
            })?;
            headers.insert(name, value);
        }
        Ok(headers)
    }
}

/// A synthetic identity for tests: invented values only.
#[cfg(test)]
pub(crate) fn synthetic() -> AppIdentity {
    AppIdentity::new(
        "SYNTHETIC_SSO",
        crate::hosts::constant_url("https://service.example.test/app"),
        ["SYNTHETIC_DI_NEW", "SYNTHETIC_DI_OLD"],
        "synthetic-login-agent/1.0",
        "synthetic-api-agent/1.0",
    )
    .with_api_header("X-Synthetic-App", "1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_json_file() {
        let identity = AppIdentity::from_json(
            br#"{
                "sso_client_id": "S",
                "service_url": "https://service.example.test/x",
                "di_client_ids": ["D1", "D2"],
                "login_user_agent": "L",
                "api_user_agent": "A",
                "api_headers": {"X-One": "1"}
            }"#,
        )
        .unwrap();
        assert_eq!(identity.di_client_ids(), ["D1", "D2"]);
        let headers = identity.api_headers().unwrap();
        assert_eq!(headers[USER_AGENT], "A");
        assert_eq!(headers["x-one"], "1");
    }

    #[test]
    fn a_wrong_file_names_the_field() {
        let err = AppIdentity::from_json(br#"{"sso_client_id": 3}"#).unwrap_err();
        assert!(matches!(err, Error::Decode { ref path } if path == "sso_client_id"));
        // A misspelt field is caught rather than silently ignored.
        let err = AppIdentity::from_json(
            br#"{"sso_client_id": "S", "service_url": "https://s.example.test",
                 "di_client_ids": ["D"], "login_user_agent": "L",
                 "api_user_agent": "A", "api_header": {}}"#,
        )
        .unwrap_err();
        assert!(matches!(err, Error::Decode { .. }), "{err:?}");
    }

    #[test]
    fn unusable_values_are_refused() {
        let url = crate::hosts::constant_url("https://s.example.test");
        let no_di = AppIdentity::new("S", url.clone(), [""], "L", "A");
        assert!(matches!(
            no_di.validate(),
            Err(Error::InvalidIdentity { .. })
        ));
        let bad_header =
            AppIdentity::new("S", url, ["D"], "L", "A").with_api_header("bad name", "v");
        assert!(matches!(
            bad_header.validate(),
            Err(Error::InvalidIdentity { .. })
        ));
        synthetic().validate().unwrap();
    }
}
