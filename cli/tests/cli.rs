//! The `connectstack` binary against a mock Garmin: logging in, MFA,
//! reads with their summaries, fields and cache, writes with their
//! safeguards and undo, and every exit code an agent relies on.

mod common;

use common::*;
use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn before_login_every_command_says_a_human_must_log_in() {
    let server = MockServer::start().await;
    let home = Home::new(&server);
    let status = home.run(&["auth", "status"]);
    assert_eq!(status.code, 0);
    assert_eq!(status.json()["logged_in"], false);

    let run = home.run(&["profile"]);
    assert_eq!(run.code, 3, "{}", run.stderr);
    assert_eq!(run.error()["error"], "login_required");
}

#[tokio::test]
async fn a_first_login_names_every_missing_flag_at_once() {
    let server = MockServer::start().await;
    let home = Home::new(&server);
    let run = home.run_with(&["auth", "login", "--password-stdin"], PASSWORD);
    assert_eq!(run.code, 2, "{}", run.stderr);
    let err = run.error();
    assert_eq!(err["flag"], "--identity");
    let message = err["message"].as_str().unwrap();
    assert!(
        message.contains("--identity") && message.contains("--username"),
        "{message}"
    );
    // Nothing was sent and nothing saved.
    assert!(!home.dir.path().join("config.json").exists());
}

#[tokio::test]
async fn login_status_and_logout_never_print_a_secret() {
    let server = MockServer::start().await;
    let home = Home::new(&server);
    home.login(&server).await;

    let status = home.run(&["auth", "status"]);
    let report = status.json();
    assert_eq!(report["logged_in"], true);
    assert_eq!(report["store"], "encrypted");
    assert_eq!(report["last_login"]["outcome"], "succeeded");
    // Within six hours of a login, an unattended one is held back.
    assert_eq!(
        report["unattended_login_blocked"]["reason"],
        "recent_attempt"
    );
    for secret in [
        PASSWORD,
        "synthetic-refresh",
        "user@example.test",
        "ST-synthetic",
    ] {
        assert!(!status.stdout.contains(secret), "{secret} printed");
    }
    // At rest, only sealed files: no token in the clear.
    for entry in std::fs::read_dir(home.dir.path().join("state")).unwrap() {
        let contents = std::fs::read(entry.unwrap().path()).unwrap();
        let text = String::from_utf8_lossy(&contents);
        assert!(!text.contains("synthetic-refresh") && !text.contains(PASSWORD));
    }

    let out = home.run(&["auth", "logout"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(home.run(&["auth", "status"]).json()["logged_in"], false);
}

#[tokio::test]
async fn a_rejected_password_exits_8_and_is_sent_once() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/mobile/api/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"responseStatus": {"type": "INVALID_USERNAME_PASSWORD"}})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let home = Home::new(&server);
    let identity = home.file("identity.json", &identity());
    let run = home.run_with(
        &[
            "auth",
            "login",
            "--identity",
            &identity,
            "--username",
            "user@example.test",
            "--password-stdin",
            "--store",
            "encrypted",
            "--remember",
        ],
        "wrong-password",
    );
    assert_eq!(run.code, 8, "{}", run.stderr);
    assert_eq!(run.error()["error"], "login_rejected");
    assert!(!run.stderr.contains("wrong-password"));
    // A refused password is not remembered.
    assert!(!home.dir.path().join("state/password.enc").exists());
}

#[tokio::test]
async fn mfa_finishes_in_a_second_invocation() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/mobile/api/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .append_header("set-cookie", "SSO=synthetic-cookie")
                .set_body_json(json!({
                    "responseStatus": {"type": "MFA_REQUIRED"},
                    "customerMfaInfo": {"mfaLastMethodUsed": "email"},
                })),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/mobile/api/mfa/verifyCode"))
        .and(body_partial_json(json!({"mfaVerificationCode": "123456"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "responseStatus": {"type": "SUCCESSFUL"},
            "serviceTicketId": "ST-synthetic",
        })))
        .expect(1)
        .mount(&server)
        .await;
    mount_token(&server).await;
    Mock::given(method("GET"))
        .and(path("/userprofile-service/socialProfile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"displayName": "x"})))
        .mount(&server)
        .await;

    let home = Home::new(&server);
    let identity = home.file("identity.json", &identity());
    let first = home.run_with(
        &[
            "auth",
            "login",
            "--identity",
            &identity,
            "--username",
            "user@example.test",
            "--password-stdin",
            "--store",
            "encrypted",
        ],
        PASSWORD,
    );
    assert_eq!(first.code, 3, "{}", first.stderr);
    let err = first.error();
    assert_eq!(
        (err["mfa"].clone(), err["method"].clone()),
        (json!(true), json!("email"))
    );
    assert_eq!(home.run(&["auth", "status"]).json()["mfa_pending"], true);

    let second = home.run(&["auth", "mfa", "--code", "123456"]);
    assert_eq!(second.code, 0, "{}", second.stderr);
    assert_eq!(second.json()["logged_in"], true);
}

async fn sleep_mock(server: &MockServer, times: u64) -> Value {
    let body = fixture("wellness/sleep.json");
    Mock::given(method("GET"))
        .and(path(
            "/wellness-service/wellness/dailySleepData/synthetic-display-name",
        ))
        .and(query_param("date", "2026-01-15"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&body))
        .expect(times)
        .mount(server)
        .await;
    body
}

#[tokio::test]
async fn reads_print_a_summary_garmins_object_or_picked_fields() {
    let server = MockServer::start().await;
    let home = Home::new(&server);
    home.login(&server).await;
    let body = sleep_mock(&server, 1).await;

    let summary = home.run(&["wellness", "sleep", "--date", "2026-01-15"]);
    assert_eq!(summary.code, 0, "{}", summary.stderr);
    let s = summary.json();
    assert_eq!(s["score"], 81);
    assert_eq!(s["deep_s"], 5400);
    assert_eq!(s["date"], "2026-01-15");
    assert!(s.get("cached_at").is_none());

    // The second run is served from the cache (the mock allows one call).
    let all = home.run(&[
        "wellness",
        "sleep",
        "--date",
        "2026-01-15",
        "--fields",
        "all",
    ]);
    let mut all = all.json();
    assert!(all.as_object_mut().unwrap().remove("cached_at").is_some());
    assert_eq!(all, body);

    let picked = home.run(&[
        "wellness",
        "sleep",
        "--date",
        "2026-01-15",
        "--fields",
        "dailySleepDTO.sleepTimeSeconds",
    ]);
    let mut picked = picked.json();
    picked.as_object_mut().unwrap().remove("cached_at");
    assert_eq!(
        picked,
        json!({"dailySleepDTO": {"sleepTimeSeconds": 27000}})
    );

    let bad = home.run(&[
        "wellness",
        "sleep",
        "--date",
        "2026-01-15",
        "--fields",
        "dailySleep",
    ]);
    assert_eq!(bad.code, 2);
    assert!(
        bad.error()["valid"]
            .as_array()
            .unwrap()
            .contains(&json!("dailySleepDTO"))
    );
}

#[tokio::test]
async fn fresh_skips_the_cache() {
    let server = MockServer::start().await;
    let home = Home::new(&server);
    home.login(&server).await;
    sleep_mock(&server, 2).await;
    for args in [
        &["wellness", "sleep", "--date", "2026-01-15"][..],
        &["wellness", "sleep", "--date", "2026-01-15", "--fresh"],
    ] {
        assert_eq!(home.run(args).code, 0);
    }
}

#[tokio::test]
async fn a_full_page_says_how_to_get_the_next() {
    let server = MockServer::start().await;
    let home = Home::new(&server);
    home.login(&server).await;
    Mock::given(method("GET"))
        .and(path("/activitylist-service/activities/search/activities"))
        .and(query_param("start", "0"))
        .and(query_param("limit", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("activities/list.json")))
        .mount(&server)
        .await;
    let list = home.run(&["activities", "list", "--limit", "2"]).json();
    assert_eq!(list["count"], 2);
    assert_eq!(list["next"], "--page 1 --limit 2");
    assert_eq!(list["items"][0]["type"], "running");
    assert_eq!(list["items"][0]["start"], "2026-01-15T08:00:00Z");
}

#[tokio::test]
async fn a_write_prints_its_undo_and_undo_reverses_it() {
    let server = MockServer::start().await;
    let home = Home::new(&server);
    home.login(&server).await;
    let stored = fixture("workouts/workout.json");
    Mock::given(method("POST"))
        .and(path("/workout-service/workout"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&stored))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/workout-service/workout/8000000001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&stored))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/workout-service/workout/8000000001"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/workout-service/workout/8000000001"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let mut new = stored.clone();
    new.as_object_mut().unwrap().remove("workoutId");
    let file = home.file("new.json", &new);
    let created = home.run(&["workouts", "create", "--from", &file]);
    assert_eq!(created.code, 0, "{}", created.stderr);
    let report = created.json();
    assert_eq!(report["write"]["performed"], true);
    assert_eq!(report["write"]["verified"], true);
    assert_eq!(report["write"]["undo"]["action"], "delete_workout");

    let saved = home.file("created.json", &report);
    let undone = home.run(&["undo", "--from", &saved]);
    assert_eq!(undone.code, 0, "{}", undone.stderr);
    assert_eq!(undone.json()["write"]["undone"]["action"], "delete_workout");

    let audit = std::fs::read_to_string(home.dir.path().join("state/audit.jsonl")).unwrap();
    assert_eq!(audit.lines().count(), 2);
    assert!(audit.contains("workouts.create") && audit.contains("\"undo\""));
}

#[tokio::test]
async fn writes_are_refused_in_read_only_mode_and_whole_replacements_need_yes() {
    let server = MockServer::start().await;
    let home = Home::new(&server);
    home.login(&server).await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/biometric-service/heartRateZones"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("training/hr_zones.json")))
        .mount(&server)
        .await;
    let zones = home.file("zones.json", &fixture("training/hr_zones.json"));

    let read_only = home.run(&[
        "training",
        "zones-set",
        "--from",
        &zones,
        "--yes",
        "--read-only",
    ]);
    assert_eq!(read_only.code, 7, "{}", read_only.stderr);
    assert_eq!(read_only.error()["error"], "write_not_allowed");

    let unconfirmed = home.run(&["training", "zones-set", "--from", &zones]);
    assert_eq!(unconfirmed.code, 2);
    assert_eq!(unconfirmed.error()["flag"], "--yes");

    let dry = home.run(&["training", "zones-set", "--from", &zones, "--dry-run"]);
    assert_eq!(dry.code, 0, "{}", dry.stderr);
    assert_eq!(dry.json()["write"]["performed"], false);
}

#[tokio::test]
async fn garmins_errors_become_fixed_exit_codes() {
    let server = MockServer::start().await;
    let home = Home::new(&server);
    home.login(&server).await;
    let cases = [
        (
            "/activity-service/activity/1",
            ResponseTemplate::new(404),
            6,
            "not_found",
        ),
        (
            "/activity-service/activity/2",
            ResponseTemplate::new(429),
            5,
            "rate_limited",
        ),
        (
            "/activity-service/activity/3",
            ResponseTemplate::new(503),
            9,
            "upstream",
        ),
        (
            "/activity-service/activity/4",
            ResponseTemplate::new(200).set_body_json(json!({"activityName": "no id"})),
            10,
            "decode",
        ),
    ];
    for (p, answer, code, kind) in cases {
        Mock::given(method("GET"))
            .and(path(p))
            .respond_with(answer)
            .mount(&server)
            .await;
        let id = p.rsplit('/').next().unwrap();
        let run = home.run(&["activities", "get", id]);
        assert_eq!(run.code, code, "{p}: {}", run.stderr);
        assert_eq!(run.error()["error"], kind);
    }
    let bad = home.run(&["activities", "get", "not-a-number"]);
    assert_eq!(bad.code, 2);
}

#[test]
fn the_schema_matches_the_committed_copy() {
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_connectstack"))
        .arg("schema")
        .output()
        .unwrap();
    assert!(run.status.success());
    let schema: Value = serde_json::from_slice(&run.stdout).unwrap();
    let committed = format!("{}/tests/schema.json", env!("CARGO_MANIFEST_DIR"));
    let pretty = serde_json::to_string_pretty(&schema).unwrap() + "\n";
    if std::env::var_os("UPDATE_SCHEMA").is_some() {
        std::fs::write(&committed, &pretty).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(&committed).unwrap_or_default(),
        pretty,
        "the schema changed: review it, then run with UPDATE_SCHEMA=1"
    );
    // Every write is marked, with what it changes and how to undo it.
    let commands = schema["commands"].as_array().unwrap();
    let writes: Vec<&str> = commands
        .iter()
        .filter(|c| c["writes"] == true)
        .map(|c| c["command"].as_str().unwrap())
        .collect();
    assert_eq!(writes.len(), 8, "{writes:?}");
    assert!(
        commands
            .iter()
            .all(|c| c["writes"] == false || c["undo"].is_string())
    );
}
