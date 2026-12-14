//! A person's login and the two-step MFA, against a mock Garmin.
//!
//! The rule under test above all: one password request per call, whatever
//! Garmin answers (ADR-0001 §2). Every mock that answers the login says how
//! many times it must be called, and the server checks that when the test
//! ends.

mod common;

use common::*;
use connectstack::store::{FileStore, MemoryStore, TokenStore as _};
use connectstack::{
    AttemptOutcome, CooldownReason, Error, ExposeSecret as _, LoginAttempt, LoginStatus,
    SecretString, SessionState, Timestamp,
};
use serde_json::json;
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn password() -> SecretString {
    SecretString::from("synthetic-password")
}

#[tokio::test]
async fn a_login_sends_the_password_once_then_exchanges_and_checks_the_ticket() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(LOGIN))
        .and(query_param("clientId", "SYNTHETIC_SSO"))
        .and(query_param("service", "https://service.example.test/app"))
        .and(header("user-agent", "synthetic-login-agent/1.0"))
        .and(body_partial_json(json!({
            "username": "user@example.test",
            "password": "synthetic-password",
        })))
        .respond_with(sso_success())
        .expect(1)
        .mount(&server)
        .await;
    mount_exchange_and_verify(&server, "first").await;

    let store = MemoryStore::new();
    let client = builder(&server, store.clone()).build().unwrap();
    let status = client
        .login("user@example.test", &password(), false)
        .await
        .unwrap();
    assert_eq!(status, LoginStatus::LoggedIn);

    let state = store.load().await.unwrap();
    let tokens = state.tokens.unwrap();
    assert_eq!(tag_of(tokens.access_token.expose_secret()), "first");
    // The client id the tokens were issued to, which refreshes must use.
    assert_eq!(tokens.client_id, "SYNTHETIC_DI_OLD");
    assert_eq!(state.last_login.unwrap().outcome, AttemptOutcome::Succeeded);
}

/// Whether an error is the expected one.
type Expect = fn(&Error) -> bool;

/// Each refusal Garmin can give, and the error and record it leaves. None
/// leads to a second request.
#[tokio::test]
async fn every_refusal_ends_the_call_after_one_request() {
    let cases: [(ResponseTemplate, Expect, AttemptOutcome); 5] = [
        (
            sso_status("INVALID_USERNAME_PASSWORD"),
            |e| matches!(e, Error::LoginRejected),
            AttemptOutcome::Failed,
        ),
        (
            sso_status("CAPTCHA_REQUIRED"),
            |e| matches!(e, Error::LoginBlocked { .. }),
            AttemptOutcome::Failed,
        ),
        (
            ResponseTemplate::new(403).set_body_string("<html>blocked</html>"),
            |e| matches!(e, Error::LoginBlocked { .. }),
            AttemptOutcome::Failed,
        ),
        (
            ResponseTemplate::new(200).set_body_string("<html>challenge</html>"),
            |e| matches!(e, Error::LoginBlocked { .. }),
            AttemptOutcome::Failed,
        ),
        (
            ResponseTemplate::new(429),
            |e| matches!(e, Error::RateLimited { .. }),
            AttemptOutcome::RateLimited,
        ),
    ];
    for (answer, expected, outcome) in cases {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(LOGIN))
            .respond_with(answer)
            .expect(1)
            .mount(&server)
            .await;
        // No ticket exchange may follow a refusal.
        Mock::given(method("POST"))
            .and(path(TOKEN))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&server)
            .await;

        let store = MemoryStore::new();
        let client = builder(&server, store.clone()).build().unwrap();
        let err = client
            .login("user@example.test", &password(), false)
            .await
            .unwrap_err();
        assert!(expected(&err), "{err:?}");
        let state = store.load().await.unwrap();
        assert!(state.tokens.is_none());
        assert_eq!(state.last_login.unwrap().outcome, outcome);
    }
}

#[tokio::test]
async fn inside_a_rate_limit_block_a_person_must_force_the_login() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(LOGIN))
        .respond_with(sso_success())
        .expect(1)
        .mount(&server)
        .await;
    mount_exchange_and_verify(&server, "forced").await;

    let mut state = SessionState::default();
    let an_hour_ago = Timestamp::from_second(Timestamp::now().as_second() - 3600).unwrap();
    state.last_login = Some(LoginAttempt::new(an_hour_ago, AttemptOutcome::RateLimited));
    let store = MemoryStore::with_state(state);
    let client = builder(&server, store.clone()).build().unwrap();

    let err = client
        .login("user@example.test", &password(), false)
        .await
        .unwrap_err();
    let Error::LoginCoolingDown { until, reason } = err else {
        panic!("expected LoginCoolingDown, got {err:?}");
    };
    assert_eq!(reason, CooldownReason::RateLimited);
    assert_eq!(until.as_second(), an_hour_ago.as_second() + 48 * 3600);

    // `force` is the person saying they know; it sends exactly one.
    let status = client
        .login("user@example.test", &password(), true)
        .await
        .unwrap();
    assert_eq!(status, LoginStatus::LoggedIn);
}

#[tokio::test]
async fn a_failed_login_does_not_hold_back_a_person_fixing_the_password() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(LOGIN))
        .respond_with(sso_success())
        .expect(1)
        .mount(&server)
        .await;
    mount_exchange_and_verify(&server, "fixed").await;

    let mut state = SessionState::default();
    state.last_login = Some(LoginAttempt::new(Timestamp::now(), AttemptOutcome::Failed));
    let client = builder(&server, MemoryStore::with_state(state))
        .build()
        .unwrap();
    client
        .login("user@example.test", &password(), false)
        .await
        .unwrap();
}

/// MFA in two invocations: the second client stands in for a second
/// process, sharing only the session file.
#[tokio::test]
async fn mfa_is_finished_by_another_process_with_the_kept_cookies() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(LOGIN))
        .respond_with(
            ResponseTemplate::new(200)
                .append_header(
                    "set-cookie",
                    "SSO_SESSION=synthetic-cookie; Path=/; HttpOnly",
                )
                .set_body_json(json!({
                    "responseStatus": {"type": "MFA_REQUIRED"},
                    "customerMfaInfo": {"mfaLastMethodUsed": "email"},
                })),
        )
        .expect(1)
        .mount(&server)
        .await;
    // A wrong code first, then the right one.
    Mock::given(method("POST"))
        .and(path(MFA))
        .and(header("cookie", "SSO_SESSION=synthetic-cookie"))
        .and(body_partial_json(json!({"mfaVerificationCode": "000000"})))
        .respond_with(sso_status("INVALID_MFA_CODE"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MFA))
        .and(header("cookie", "SSO_SESSION=synthetic-cookie"))
        .and(body_partial_json(json!({
            "mfaVerificationCode": "123456",
            "mfaMethod": "email",
        })))
        .respond_with(sso_success())
        .expect(1)
        .mount(&server)
        .await;
    mount_exchange_and_verify(&server, "after-mfa").await;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("session.json");

    let first = builder(&server, FileStore::new(&file)).build().unwrap();
    let status = first
        .login("user@example.test", &password(), false)
        .await
        .unwrap();
    assert_eq!(
        status,
        LoginStatus::MfaRequired {
            method: "email".to_owned()
        }
    );
    assert!(first.status().await.unwrap().mfa_pending);
    // The cookie is in the session file, which is owner-only.
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("SSO_SESSION")
    );

    let second = builder(&server, FileStore::new(&file)).build().unwrap();
    let err = second.complete_mfa("000000").await.unwrap_err();
    assert!(matches!(err, Error::MfaRejected), "{err:?}");
    // A wrong code keeps the login waiting.
    assert!(second.status().await.unwrap().mfa_pending);

    second.complete_mfa(" 123456 ").await.unwrap();
    let state = FileStore::new(&file).load().await.unwrap();
    assert!(state.mfa.is_none());
    assert_eq!(
        tag_of(state.tokens.unwrap().access_token.expose_secret()),
        "after-mfa"
    );
    assert_eq!(state.last_login.unwrap().outcome, AttemptOutcome::Succeeded);

    // Nothing left to complete.
    assert!(matches!(
        second.complete_mfa("123456").await,
        Err(Error::MfaNotPending { expired: false })
    ));
}

#[tokio::test]
async fn logout_forgets_the_tokens_but_not_the_guard() {
    let server = MockServer::start().await;
    let mut state = SessionState::default();
    state.tokens = Some(tokens("t", 3600));
    state.last_login = Some(LoginAttempt::new(
        Timestamp::now(),
        AttemptOutcome::Succeeded,
    ));
    let store = MemoryStore::with_state(state);
    let client = builder(&server, store.clone()).build().unwrap();

    client.logout().await.unwrap();
    let state = store.load().await.unwrap();
    assert!(state.tokens.is_none());
    assert!(state.last_login.is_some());
    let status = client.status().await.unwrap();
    assert!(!status.logged_in);
    assert!(status.unattended_login_blocked.is_some());
}
