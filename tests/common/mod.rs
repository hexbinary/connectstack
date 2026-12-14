//! Shared helpers for the integration tests: a mock Garmin (SSO, DI token
//! endpoint and API on one wiremock server) and synthetic tokens. Every
//! value is invented.

#![allow(dead_code, unreachable_pub)]

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use connectstack::store::TokenStore;
use connectstack::{AppIdentity, Client, ClientBuilder, SecretString, Timestamp, TokenSet, Url};
use serde_json::json;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const LOGIN: &str = "/mobile/api/login";
pub const MFA: &str = "/mobile/api/mfa/verifyCode";
pub const TOKEN: &str = "/di-oauth2-service/oauth/token";
pub const VERIFY: &str = "/userprofile-service/socialProfile";

pub fn identity() -> AppIdentity {
    AppIdentity::new(
        "SYNTHETIC_SSO",
        Url::parse("https://service.example.test/app").unwrap(),
        ["SYNTHETIC_DI_NEW", "SYNTHETIC_DI_OLD"],
        "synthetic-login-agent/1.0",
        "synthetic-api-agent/1.0",
    )
    .with_api_header("X-Synthetic-App", "1")
}

/// A client pointed at `server` for every host, with no pacing.
pub fn builder(server: &MockServer, store: impl TokenStore + 'static) -> ClientBuilder {
    let base = Url::parse(&server.uri()).unwrap();
    Client::builder(identity())
        .sso_base(base.clone())
        .di_token_url(base.join(TOKEN).unwrap())
        .api_base(base.clone())
        .web_base(base)
        .token_store(store)
        .pace(Duration::ZERO)
        .retry_wait(Duration::from_millis(10))
}

/// A JWT-shaped access token expiring `in_seconds` from now, issued to
/// `client_id`, with `tag` to tell tokens apart.
pub fn jwt(tag: &str, client_id: &str, in_seconds: i64) -> String {
    let exp = Timestamp::now().as_second() + in_seconds;
    let encode = |s: String| URL_SAFE_NO_PAD.encode(s);
    format!(
        "{}.{}.sig-{tag}",
        encode(r#"{"alg":"none"}"#.to_owned()),
        encode(format!(
            r#"{{"exp":{exp},"client_id":"{client_id}","tag":"{tag}"}}"#
        ))
    )
}

/// The DI token endpoint's answer.
pub fn token_answer(tag: &str, client_id: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "access_token": jwt(tag, client_id, 29 * 3600),
        "refresh_token": format!("refresh-{tag}"),
        "token_type": "bearer",
        "expires_in": 29 * 3600,
    }))
}

/// Stored tokens, expiring `in_seconds` from now.
pub fn tokens(tag: &str, in_seconds: i64) -> TokenSet {
    TokenSet::new(
        SecretString::from(jwt(tag, "SYNTHETIC_DI_NEW", in_seconds)),
        SecretString::from(format!("refresh-{tag}")),
        "SYNTHETIC_DI_NEW",
        Timestamp::from_second(Timestamp::now().as_second() + in_seconds).unwrap(),
    )
}

pub fn sso_success() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "responseStatus": {"type": "SUCCESSFUL"},
        "serviceTicketId": "ST-synthetic-ticket",
    }))
}

pub fn sso_status(kind: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"responseStatus": {"type": kind}}))
}

/// Mounts a working ticket exchange (the newer DI client id refused, the
/// older accepted, as a client id rotation would look) and token check.
pub async fn mount_exchange_and_verify(server: &MockServer, tag: &str) {
    Mock::given(method("POST"))
        .and(path(TOKEN))
        .and(body_string_contains("service_ticket=ST-synthetic-ticket"))
        .and(body_string_contains("client_id=SYNTHETIC_DI_NEW"))
        .respond_with(ResponseTemplate::new(400))
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path(TOKEN))
        .and(body_string_contains("service_ticket=ST-synthetic-ticket"))
        .and(body_string_contains("client_id=SYNTHETIC_DI_OLD"))
        .respond_with(token_answer(tag, "SYNTHETIC_DI_OLD"))
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(VERIFY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(server)
        .await;
}

/// The tag inside a bearer token made by [`jwt`].
pub fn tag_of(token: &str) -> String {
    token
        .rsplit_once(".sig-")
        .map(|(_, tag)| tag.to_owned())
        .unwrap_or_default()
}

/// A fixture file's JSON, from `tests/fixtures/`.
pub fn fixture(path: &str) -> serde_json::Value {
    let full = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&full).unwrap()).unwrap()
}

/// A client already holding fresh tokens, so no login or refresh happens.
pub fn logged_in(server: &MockServer) -> Client {
    let mut state = connectstack::SessionState::default();
    state.tokens = Some(tokens("api", 20 * 3600));
    builder(server, connectstack::store::MemoryStore::with_state(state))
        .build()
        .unwrap()
}
