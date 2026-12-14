//! Talking to Garmin's SSO and DI token endpoint (ADR-0001 §2, §4, §7).
//!
//! Ported from `garminconnect` 0.3.16 (MIT, Copyright (c) 2020-2026 Ron
//! Klinkien; notice in `LICENSE-THIRD-PARTY`): the request shapes and
//! answers of `Client._do_mobile_login`, `_complete_mfa`,
//! `_exchange_service_ticket` and `_refresh_di_token`. The departures are
//! ours (ADR-0001 §2): one strategy, one password request per call, no
//! fallback on a 429, a 403 or a captcha, and one MFA endpoint.
//!
//! Everything here is crate-private on purpose. A password request is sent
//! only through [`Client`](crate::Client), which checks the login guard
//! first and records the attempt, so no caller can loop a login.

use jiff::Timestamp;
use reqwest::header::{
    ACCEPT, AUTHORIZATION, CACHE_CONTROL, COOKIE, HeaderMap, HeaderValue, ORIGIN, USER_AGENT,
};
use reqwest::redirect::Policy;
use reqwest::{Response, StatusCode};
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, Serialize};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use crate::cookies::CookieJar;
use crate::hosts::{Hosts, SERVICE_TICKET_GRANT};
use crate::http::retry_after;
use crate::{AppIdentity, Error, MfaContinuation, TokenSet};

/// No login step should take this long; a stalled connection fails instead
/// of hanging the caller.
const TIMEOUT: Duration = Duration::from_secs(30);

const LOGIN_PATH: &str = "/mobile/api/login";
const MFA_PATH: &str = "/mobile/api/mfa/verifyCode";
/// A light read that needs a working token; it confirms the API accepts a
/// new login's token (`garminconnect`'s `_verify_token`).
const VERIFY_PATH: &str = "/userprofile-service/socialProfile";

/// What a password login produced.
pub(crate) enum Login {
    /// Logged in.
    Tokens(TokenSet),
    /// Garmin sent a one-time code; the login continues with it.
    Mfa(MfaContinuation),
}

/// Logs in, completes MFA, refreshes. Cheap to clone.
#[derive(Debug, Clone)]
pub(crate) struct Authenticator {
    identity: AppIdentity,
    hosts: Hosts,
    http: reqwest::Client,
    api_headers: HeaderMap,
}

impl Authenticator {
    pub(crate) fn new(identity: AppIdentity, hosts: Hosts) -> Result<Self, Error> {
        identity.validate()?;
        let api_headers = identity.api_headers()?;
        // No automatic redirects: no step here expects one, and following
        // one could carry a ticket somewhere unexpected.
        let http = reqwest::Client::builder()
            .redirect(Policy::none())
            .timeout(TIMEOUT)
            .build()?;
        Ok(Self {
            identity,
            hosts,
            http,
            api_headers,
        })
    }

    /// Sends the password, once. Never retried, whatever the answer.
    pub(crate) async fn login(
        &self,
        username: &str,
        password: &SecretString,
    ) -> Result<Login, Error> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body<'a> {
            username: &'a str,
            password: &'a str,
            remember_me: bool,
            captcha_token: &'a str,
        }
        let url = self.sso_url(LOGIN_PATH);
        let mut jar = CookieJar::new(&self.hosts.sso, Vec::new());
        let response = self
            .http
            .post(url)
            .headers(self.sso_headers()?)
            .json(&Body {
                username,
                password: password.expose_secret(),
                remember_me: true,
                captcha_token: "",
            })
            .send()
            .await?;
        jar.absorb(&response);
        match sso_answer(response, Step::Login).await? {
            Answer::Ticket(ticket) => Ok(Login::Tokens(self.finish(&ticket).await?)),
            Answer::Mfa(method) => Ok(Login::Mfa(MfaContinuation::new(
                method,
                Timestamp::now(),
                jar.into_cookies(),
            ))),
        }
    }

    /// Sends the one-time code for a pending login, once.
    pub(crate) async fn complete_mfa(
        &self,
        pending: &MfaContinuation,
        code: &str,
    ) -> Result<TokenSet, Error> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body<'a> {
            mfa_method: &'a str,
            mfa_verification_code: &'a str,
            remember_my_browser: bool,
            reconsent_list: [&'a str; 0],
            mfa_setup: bool,
        }
        let url = self.sso_url(MFA_PATH);
        let jar = CookieJar::new(&self.hosts.sso, pending.cookies().to_vec());
        let mut request = self.http.post(url.clone()).headers(self.sso_headers()?);
        if let Some(cookies) = jar.header_for(&url) {
            request = request.header(COOKIE, cookies);
        }
        let response = request
            .json(&Body {
                mfa_method: pending.method(),
                mfa_verification_code: code.trim(),
                remember_my_browser: true,
                reconsent_list: [],
                mfa_setup: false,
            })
            .send()
            .await?;
        match sso_answer(response, Step::Mfa).await? {
            Answer::Ticket(ticket) => self.finish(&ticket).await,
            Answer::Mfa(_) => Err(Error::MfaRejected),
        }
    }

    /// Renews `tokens` with their refresh token. Garmin rotates it: save
    /// the result before using it.
    pub(crate) async fn refresh(&self, tokens: &TokenSet) -> Result<TokenSet, Error> {
        let response = self
            .di_request(&tokens.client_id)
            .form(&[
                ("grant_type", "refresh_token"),
                ("client_id", tokens.client_id.as_str()),
                ("refresh_token", tokens.refresh_token.expose_secret()),
            ])
            .send()
            .await?;
        let status = response.status();
        match status {
            s if s.is_success() => {
                let body = zeroize::Zeroizing::new(response.bytes().await?.to_vec());
                TokenSet::from_token_response(
                    &body,
                    &tokens.client_id,
                    Some(&tokens.refresh_token),
                    Timestamp::now(),
                )
            }
            // The refresh token is dead (expired, revoked, or spent by
            // another program sharing it).
            StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED => {
                Err(Error::LoginRequired { mfa: false })
            }
            _ => Err(unexpected_status(&response)),
        }
    }

    /// The SSO URL for `path`, with the app's login parameters.
    fn sso_url(&self, path: &str) -> url::Url {
        let mut url = self.hosts.sso_endpoint(path);
        url.query_pairs_mut()
            .append_pair("clientId", self.identity.sso_client_id())
            .append_pair("locale", "en-US")
            .append_pair("service", self.identity.service_url().as_str());
        url
    }

    /// Headers for the login and MFA requests.
    fn sso_headers(&self) -> Result<HeaderMap, Error> {
        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_str(self.identity.login_user_agent()).map_err(|_| {
                Error::InvalidIdentity {
                    reason: "login_user_agent is not a valid header value",
                }
            })?,
        );
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/plain, */*"),
        );
        if let Ok(origin) = HeaderValue::from_str(&self.hosts.sso.origin().ascii_serialization()) {
            headers.insert(ORIGIN, origin);
        }
        Ok(headers)
    }

    /// A POST to the DI token endpoint, authenticated as `client_id`.
    fn di_request(&self, client_id: &str) -> reqwest::RequestBuilder {
        let mut basic = HeaderValue::from_str(&format!(
            "Basic {}",
            STANDARD.encode(format!("{client_id}:"))
        ))
        .unwrap_or_else(|_| HeaderValue::from_static("Basic"));
        basic.set_sensitive(true);
        self.http
            .post(self.hosts.di_token.clone())
            .headers(self.api_headers.clone())
            .header(AUTHORIZATION, basic)
            .header(ACCEPT, "application/json")
            .header(CACHE_CONTROL, "no-cache")
    }

    /// Turns a service ticket into checked tokens.
    async fn finish(&self, ticket: &SecretString) -> Result<TokenSet, Error> {
        let tokens = self.exchange(ticket).await?;
        self.verify(&tokens).await?;
        Ok(tokens)
    }

    /// Exchanges a service ticket for tokens, trying the identity's DI
    /// client ids in order. A ticket exchange is not a password attempt,
    /// but a 429 still stops it at once.
    async fn exchange(&self, ticket: &SecretString) -> Result<TokenSet, Error> {
        for client_id in self.identity.di_client_ids() {
            if client_id.trim().is_empty() {
                continue;
            }
            let response = self
                .di_request(client_id)
                .form(&[
                    ("client_id", client_id.as_str()),
                    ("service_ticket", ticket.expose_secret()),
                    ("grant_type", SERVICE_TICKET_GRANT),
                    ("service_url", self.identity.service_url().as_str()),
                ])
                .send()
                .await?;
            let status = response.status();
            if status == StatusCode::TOO_MANY_REQUESTS {
                return Err(unexpected_status(&response));
            }
            if !status.is_success() {
                tracing::debug!(
                    status = status.as_u16(),
                    "ticket exchange refused for one DI client id"
                );
                continue;
            }
            let body = zeroize::Zeroizing::new(response.bytes().await?.to_vec());
            return TokenSet::from_token_response(&body, client_id, None, Timestamp::now());
        }
        Err(Error::LoginFlowChanged {
            step: "service ticket exchange",
        })
    }

    /// Checks that the API accepts a new login's tokens. Only a definite
    /// refusal fails the login; anything else is inconclusive and kept.
    async fn verify(&self, tokens: &TokenSet) -> Result<(), Error> {
        let mut url = self.hosts.api.clone();
        url.set_path(VERIFY_PATH);
        let response = self
            .http
            .get(url)
            .headers(self.api_headers.clone())
            .bearer_auth(tokens.access_token.expose_secret())
            .send()
            .await?;
        match response.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(Error::LoginFlowChanged {
                step: "token check: the API refused the new token",
            }),
            status => {
                if !status.is_success() {
                    tracing::debug!(status = status.as_u16(), "token check inconclusive");
                }
                Ok(())
            }
        }
    }
}

/// Which SSO step an answer belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Login,
    Mfa,
}

/// What an SSO answer means, when it is not an error.
#[derive(Debug)]
enum Answer {
    Ticket(SecretString),
    Mfa(String),
}

/// Reads and classifies an SSO answer.
async fn sso_answer(response: Response, step: Step) -> Result<Answer, Error> {
    let status = response.status();
    let wait = retry_after(response.headers());
    let body = zeroize::Zeroizing::new(response.bytes().await?.to_vec());
    classify(status, wait, &body, step)
}

/// The SSO's answer, as far as connectstack reads it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SsoBody {
    response_status: Option<ResponseStatus>,
    service_ticket_id: Option<String>,
    customer_mfa_info: Option<MfaInfo>,
    error: Option<ErrorBody>,
}

#[derive(Deserialize)]
struct ResponseStatus {
    #[serde(rename = "type")]
    kind: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MfaInfo {
    mfa_last_method_used: Option<String>,
}

#[derive(Deserialize)]
struct ErrorBody {
    #[serde(rename = "status-code")]
    status_code: Option<String>,
}

/// What an SSO answer means. Every answer but a ticket or an MFA request is
/// an error, and none of them leads to another attempt.
fn classify(
    status: StatusCode,
    retry_after: Option<Duration>,
    body: &[u8],
    step: Step,
) -> Result<Answer, Error> {
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Err(Error::RateLimited { retry_after });
    }
    if status == StatusCode::FORBIDDEN {
        return Err(Error::LoginBlocked {
            reason: "HTTP 403 from the login",
        });
    }
    let Ok(parsed) = serde_json::from_slice::<SsoBody>(body) else {
        // Cloudflare answers a client it distrusts with an HTML page.
        return Err(if status.is_success() {
            Error::LoginBlocked {
                reason: "a page instead of the login's JSON (a challenge)",
            }
        } else {
            Error::Upstream {
                status: status.as_u16(),
            }
        });
    };
    if parsed.error.as_ref().and_then(|e| e.status_code.as_deref()) == Some("429") {
        return Err(Error::RateLimited { retry_after });
    }
    let kind = parsed.response_status.and_then(|s| s.kind);
    match (kind.as_deref(), step) {
        (Some("SUCCESSFUL"), _) => parsed
            .service_ticket_id
            .filter(|t| !t.is_empty())
            .map(|t| Answer::Ticket(SecretString::from(t)))
            .ok_or(Error::LoginFlowChanged {
                step: "login answer without a service ticket",
            }),
        (Some("MFA_REQUIRED"), Step::Login) => Ok(Answer::Mfa(
            parsed
                .customer_mfa_info
                .and_then(|i| i.mfa_last_method_used)
                .unwrap_or_else(|| "email".to_owned()),
        )),
        (Some("CAPTCHA_REQUIRED"), _) => Err(Error::LoginBlocked {
            reason: "captcha required",
        }),
        (Some("INVALID_USERNAME_PASSWORD"), Step::Login) => Err(Error::LoginRejected),
        (_, Step::Mfa) => Err(Error::MfaRejected),
        (_, Step::Login) if !status.is_success() => Err(Error::Upstream {
            status: status.as_u16(),
        }),
        (_, Step::Login) => Err(Error::LoginFlowChanged {
            step: "login answer",
        }),
    }
}

/// The error for a response status no step expects.
fn unexpected_status(response: &Response) -> Error {
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        Error::RateLimited {
            retry_after: retry_after(response.headers()),
        }
    } else {
        Error::Upstream {
            status: status.as_u16(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(status: u16, body: &str) -> Result<Answer, Error> {
        classify(
            StatusCode::from_u16(status).unwrap(),
            None,
            body.as_bytes(),
            Step::Login,
        )
    }

    fn mfa(status: u16, body: &str) -> Result<Answer, Error> {
        classify(
            StatusCode::from_u16(status).unwrap(),
            None,
            body.as_bytes(),
            Step::Mfa,
        )
    }

    #[test]
    fn a_success_carries_the_ticket() {
        let answer = login(
            200,
            r#"{"responseStatus":{"type":"SUCCESSFUL"},"serviceTicketId":"ST-synthetic"}"#,
        )
        .unwrap();
        let Answer::Ticket(ticket) = answer else {
            panic!("expected a ticket");
        };
        assert_eq!(ticket.expose_secret(), "ST-synthetic");
        assert!(matches!(
            login(200, r#"{"responseStatus":{"type":"SUCCESSFUL"}}"#),
            Err(Error::LoginFlowChanged { .. })
        ));
    }

    #[test]
    fn mfa_names_its_method() {
        let body = r#"{"responseStatus":{"type":"MFA_REQUIRED"},"customerMfaInfo":{"mfaLastMethodUsed":"sms"}}"#;
        assert!(matches!(login(200, body), Ok(Answer::Mfa(m)) if m == "sms"));
        let body = r#"{"responseStatus":{"type":"MFA_REQUIRED"}}"#;
        assert!(matches!(login(200, body), Ok(Answer::Mfa(m)) if m == "email"));
    }

    #[test]
    fn every_refusal_is_an_error_of_its_own_kind() {
        assert!(matches!(
            login(
                200,
                r#"{"responseStatus":{"type":"INVALID_USERNAME_PASSWORD"}}"#
            ),
            Err(Error::LoginRejected)
        ));
        assert!(matches!(
            login(200, r#"{"responseStatus":{"type":"CAPTCHA_REQUIRED"}}"#),
            Err(Error::LoginBlocked { .. })
        ));
        assert!(matches!(login(429, ""), Err(Error::RateLimited { .. })));
        assert!(matches!(
            login(200, r#"{"error":{"status-code":"429"}}"#),
            Err(Error::RateLimited { .. })
        ));
        assert!(matches!(login(403, "{}"), Err(Error::LoginBlocked { .. })));
        assert!(matches!(
            login(200, "<html>challenge</html>"),
            Err(Error::LoginBlocked { .. })
        ));
        assert!(matches!(
            login(502, "<html/>"),
            Err(Error::Upstream { status: 502 })
        ));
        assert!(matches!(
            login(200, r#"{"responseStatus":{"type":"SOMETHING_NEW"}}"#),
            Err(Error::LoginFlowChanged { .. })
        ));
    }

    #[test]
    fn at_the_mfa_step_anything_but_a_ticket_is_a_rejected_code() {
        assert!(matches!(
            mfa(200, r#"{"responseStatus":{"type":"INVALID_MFA_CODE"}}"#),
            Err(Error::MfaRejected)
        ));
        assert!(matches!(
            mfa(200, r#"{"responseStatus":{"type":"MFA_REQUIRED"}}"#),
            Err(Error::MfaRejected)
        ));
        assert!(matches!(mfa(429, ""), Err(Error::RateLimited { .. })));
        assert!(matches!(
            mfa(
                200,
                r#"{"responseStatus":{"type":"SUCCESSFUL"},"serviceTicketId":"ST-x"}"#
            ),
            Ok(Answer::Ticket(_))
        ));
    }
}
