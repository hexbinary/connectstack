//! The token lifecycle and unattended re-login, against a mock Garmin:
//! refresh before expiry, save before use, 401 handling, and the login
//! guard holding back a client with no person present (ADR-0001 §4–§6).

mod common;

use common::*;
use connectstack::store::{MemoryStore, TokenStore as _};
use connectstack::{
    AttemptOutcome, CooldownReason, Error, ExposeSecret as _, LoginAttempt, PasswordSource,
    SecretString, SessionState, Timestamp,
};
use serde_json::json;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const DATA: &str = "/synthetic-service/data";

fn source() -> PasswordSource {
    PasswordSource::new("user@example.test", || {
        Ok(SecretString::from("synthetic-password"))
    })
}

fn hours_ago(hours: i64) -> Timestamp {
    Timestamp::from_second(Timestamp::now().as_second() - hours * 3600).unwrap()
}

fn state_with(tokens: Option<connectstack::TokenSet>, last: Option<LoginAttempt>) -> SessionState {
    let mut state = SessionState::default();
    state.tokens = tokens;
    state.last_login = last;
    state
}

/// The data endpoint, answering only `bearer` (by tag).
async fn mount_data(server: &MockServer, tag: &str, times: u64) {
    Mock::given(method("GET"))
        .and(path(DATA))
        .and(header("x-synthetic-app", "1"))
        .and(header("user-agent", "synthetic-api-agent/1.0"))
        .and(BearerTag(tag.to_owned()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .expect(times)
        .mount(server)
        .await;
}

/// Matches a request whose bearer token carries `tag`.
struct BearerTag(String);

impl wiremock::Match for BearerTag {
    fn matches(&self, request: &wiremock::Request) -> bool {
        request
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|token| tag_of(token) == self.0)
    }
}

async fn mount_refresh(server: &MockServer, from: &str, answer: ResponseTemplate, times: u64) {
    Mock::given(method("POST"))
        .and(path(TOKEN))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains(format!(
            "refresh_token=refresh-{from}"
        )))
        .and(header("x-synthetic-app", "1"))
        .respond_with(answer)
        .expect(times)
        .mount(server)
        .await;
}

async fn mount_login(server: &MockServer, answer: ResponseTemplate, times: u64) {
    Mock::given(method("POST"))
        .and(path(LOGIN))
        .respond_with(answer)
        .expect(times)
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_fresh_token_is_used_as_is() {
    let server = MockServer::start().await;
    mount_data(&server, "fresh", 1).await;
    let store = MemoryStore::with_state(state_with(Some(tokens("fresh", 3600)), None));
    let client = builder(&server, store).build().unwrap();
    assert_eq!(client.get_json(DATA, &[]).await.unwrap()["ok"], true);
    assert_eq!(client.requests_made(), 1);
}

#[tokio::test]
async fn an_expiring_token_is_refreshed_and_saved_before_use() {
    let server = MockServer::start().await;
    // Ten minutes left: inside the fifteen-minute margin.
    mount_refresh(&server, "old", token_answer("new", "SYNTHETIC_DI_NEW"), 1).await;
    mount_data(&server, "new", 2).await;
    let store = MemoryStore::with_state(state_with(Some(tokens("old", 600)), None));
    let client = builder(&server, store.clone()).build().unwrap();

    client.get_json(DATA, &[]).await.unwrap();
    let saved = store.load().await.unwrap().tokens.unwrap();
    assert_eq!(tag_of(saved.access_token.expose_secret()), "new");
    assert_eq!(saved.refresh_token.expose_secret(), "refresh-new");

    // The second call uses the saved token: no second refresh.
    client.get_json(DATA, &[]).await.unwrap();
}

#[tokio::test]
async fn a_401_refreshes_once_and_retries_once() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(DATA))
        .and(BearerTag("revoked".to_owned()))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    mount_refresh(
        &server,
        "revoked",
        token_answer("renewed", "SYNTHETIC_DI_NEW"),
        1,
    )
    .await;
    mount_data(&server, "renewed", 1).await;
    let store = MemoryStore::with_state(state_with(Some(tokens("revoked", 3600)), None));
    let client = builder(&server, store).build().unwrap();
    client.get_json(DATA, &[]).await.unwrap();
}

#[tokio::test]
async fn a_dead_refresh_token_without_a_password_needs_a_person() {
    let server = MockServer::start().await;
    mount_refresh(&server, "dead", ResponseTemplate::new(400), 1).await;
    mount_login(&server, sso_success(), 0).await;
    let store = MemoryStore::with_state(state_with(Some(tokens("dead", 60)), None));
    let client = builder(&server, store.clone()).build().unwrap();

    let err = client.get_json(DATA, &[]).await.unwrap_err();
    assert!(
        matches!(err, Error::LoginRequired { mfa: false }),
        "{err:?}"
    );
    // The dead tokens are dropped.
    assert!(store.load().await.unwrap().tokens.is_none());
}

#[tokio::test]
async fn a_dead_refresh_token_leads_to_one_unattended_login() {
    let server = MockServer::start().await;
    mount_refresh(&server, "dead", ResponseTemplate::new(401), 1).await;
    mount_login(&server, sso_success(), 1).await;
    mount_exchange_and_verify(&server, "relogged").await;
    mount_data(&server, "relogged", 1).await;
    // The last login was a week ago: the guard allows one.
    let store = MemoryStore::with_state(state_with(
        Some(tokens("dead", 60)),
        Some(LoginAttempt::new(
            hours_ago(24 * 7),
            AttemptOutcome::Succeeded,
        )),
    ));
    let client = builder(&server, store.clone())
        .password(source())
        .build()
        .unwrap();

    client.get_json(DATA, &[]).await.unwrap();
    let state = store.load().await.unwrap();
    assert_eq!(state.last_login.unwrap().outcome, AttemptOutcome::Succeeded);
    assert_eq!(
        tag_of(state.tokens.unwrap().access_token.expose_secret()),
        "relogged"
    );
}

/// The guard's three rules, as an unattended client meets them. In each
/// case no password request may be sent at all.
#[tokio::test]
async fn the_guard_holds_back_unattended_logins() {
    let cases = [
        (
            AttemptOutcome::Succeeded,
            1,
            6,
            CooldownReason::RecentAttempt,
        ),
        (AttemptOutcome::Failed, 5, 24, CooldownReason::FailedAttempt),
        // A crash mid-login counts as a failure.
        (
            AttemptOutcome::Pending,
            5,
            24,
            CooldownReason::FailedAttempt,
        ),
        (
            AttemptOutcome::RateLimited,
            30,
            48,
            CooldownReason::RateLimited,
        ),
    ];
    for (outcome, ago, wait, expected) in cases {
        let server = MockServer::start().await;
        mount_login(&server, sso_success(), 0).await;
        let at = hours_ago(ago);
        // Never logged in on this store: the first call needs a login.
        let store = MemoryStore::with_state(state_with(None, Some(LoginAttempt::new(at, outcome))));
        let client = builder(&server, store).password(source()).build().unwrap();

        let err = client.get_json(DATA, &[]).await.unwrap_err();
        let Error::LoginCoolingDown { until, reason } = err else {
            panic!("{outcome:?}: expected LoginCoolingDown, got {err:?}");
        };
        assert_eq!(reason, expected, "{outcome:?}");
        assert_eq!(
            until.as_second(),
            at.as_second() + wait * 3600,
            "{outcome:?}"
        );
    }
}

#[tokio::test]
async fn a_rate_limited_unattended_login_blocks_the_next_run() {
    let server = MockServer::start().await;
    mount_login(&server, ResponseTemplate::new(429), 1).await;
    let store = MemoryStore::new();

    // Two "runs": two clients on one store, as a cron job would be.
    for run in 0..2 {
        let client = builder(&server, store.clone())
            .password(source())
            .build()
            .unwrap();
        let err = client.get_json(DATA, &[]).await.unwrap_err();
        match run {
            0 => assert!(matches!(err, Error::RateLimited { .. }), "{err:?}"),
            _ => assert!(
                matches!(
                    err,
                    Error::LoginCoolingDown {
                        reason: CooldownReason::RateLimited,
                        ..
                    }
                ),
                "{err:?}"
            ),
        }
    }
}

#[tokio::test]
async fn an_unattended_login_that_meets_mfa_keeps_it_for_a_person() {
    let server = MockServer::start().await;
    mount_login(
        &server,
        ResponseTemplate::new(200).set_body_json(json!({
            "responseStatus": {"type": "MFA_REQUIRED"},
        })),
        1,
    )
    .await;
    let store = MemoryStore::new();
    let client = builder(&server, store.clone())
        .password(source())
        .build()
        .unwrap();

    let err = client.get_json(DATA, &[]).await.unwrap_err();
    assert!(matches!(err, Error::LoginRequired { mfa: true }), "{err:?}");
    let status = client.status().await.unwrap();
    assert!(status.mfa_pending);
    // And it does not try again while the code is pending.
    let err = client.get_json(DATA, &[]).await.unwrap_err();
    assert!(matches!(err, Error::LoginRequired { mfa: true }), "{err:?}");
}

#[tokio::test]
async fn a_store_that_cannot_record_the_attempt_sends_nothing() {
    use connectstack::StoreError;
    use connectstack::store::{BoxFuture, StoreGuard, TokenStore};

    /// Loads an empty session, refuses every save.
    struct ReadOnly;
    impl TokenStore for ReadOnly {
        fn load(&self) -> BoxFuture<'_, Result<SessionState, StoreError>> {
            Box::pin(async { Ok(SessionState::default()) })
        }
        fn save<'a>(&'a self, _: &'a SessionState) -> BoxFuture<'a, Result<(), StoreError>> {
            Box::pin(async { Err(StoreError::Io(std::io::Error::other("read-only"))) })
        }
        fn lock(&self) -> BoxFuture<'_, Result<StoreGuard, StoreError>> {
            Box::pin(async { Ok(StoreGuard::new(())) })
        }
    }

    let server = MockServer::start().await;
    mount_login(&server, sso_success(), 0).await;
    let client = builder(&server, ReadOnly)
        .password(source())
        .build()
        .unwrap();
    let err = client.get_json(DATA, &[]).await.unwrap_err();
    assert!(matches!(err, Error::Store(_)), "{err:?}");
}

#[tokio::test]
async fn raw_paths_cannot_leave_the_api_host() {
    let server = MockServer::start().await;
    let client = builder(&server, MemoryStore::new()).build().unwrap();
    for bad in ["relative", "//elsewhere.example.test/x", "/x?y=1", "/x#y"] {
        let err = client.get_json(bad, &[]).await.unwrap_err();
        assert!(
            matches!(err, Error::InvalidRequest { .. }),
            "{bad}: {err:?}"
        );
    }
}

#[tokio::test]
async fn refresh_on_demand_rotates_and_saves() {
    let server = MockServer::start().await;
    mount_refresh(
        &server,
        "valid",
        token_answer("rotated", "SYNTHETIC_DI_NEW"),
        1,
    )
    .await;
    let store = MemoryStore::with_state(state_with(Some(tokens("valid", 20 * 3600)), None));
    let client = builder(&server, store.clone()).build().unwrap();
    client.refresh().await.unwrap();
    let saved = store.load().await.unwrap().tokens.unwrap();
    assert_eq!(saved.refresh_token.expose_secret(), "refresh-rotated");

    let empty = builder(&server, MemoryStore::new()).build().unwrap();
    assert!(matches!(
        empty.refresh().await,
        Err(Error::LoginRequired { mfa: false })
    ));
}
