//! Running the built `connectstack` binary against a mock Garmin
//! (ADR-0004 §9): a temporary home per test, every host at the mock
//! server through the hidden `CONNECTSTACK_TEST_BASE`. Every value is
//! invented.

// Test helpers: not every test uses all of them, and a failed setup should
// panic loudly. (Clippy does not treat these helpers as test code.)
#![allow(dead_code, unreachable_pub, clippy::unwrap_used, clippy::panic)]

use std::io::Write as _;
use std::process::{Command, Stdio};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use tempfile::TempDir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const PASSWORD: &str = "synthetic-password";

/// What a run printed and how it ended.
pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|_| {
            panic!(
                "stdout is not JSON: {}\nstderr: {}",
                self.stdout, self.stderr
            )
        })
    }

    pub fn error(&self) -> Value {
        serde_json::from_str(self.stderr.trim())
            .unwrap_or_else(|_| panic!("stderr is not one JSON object: {}", self.stderr))
    }
}

/// A temporary CLI home pointed at `server`.
pub struct Home {
    pub dir: TempDir,
    base: String,
}

impl Home {
    pub fn new(server: &MockServer) -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            base: server.uri(),
        }
    }

    /// Runs the binary with `args`, `stdin` on standard input.
    pub fn run_with(&self, args: &[&str], stdin: &str) -> Run {
        let mut child = Command::new(env!("CARGO_BIN_EXE_connectstack"))
            .args(args)
            .env("CONNECTSTACK_HOME", self.dir.path())
            .env("CONNECTSTACK_TEST_BASE", &self.base)
            .env_remove("SSH_CONNECTION")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        Run {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: String::from_utf8(output.stderr).unwrap(),
        }
    }

    pub fn run(&self, args: &[&str]) -> Run {
        self.run_with(args, "")
    }

    /// Writes `value` to a file in the home and returns its path.
    pub fn file(&self, name: &str, value: &Value) -> String {
        let path = self.dir.path().join(name);
        std::fs::write(&path, value.to_string()).unwrap();
        path.display().to_string()
    }

    /// Logs in against the mock, with the encrypted store.
    pub async fn login(&self, server: &MockServer) {
        mount_login_success(server).await;
        let identity = self.file("identity-in.json", &identity());
        let run = self.run_with(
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
        assert_eq!(run.code, 0, "login failed: {}", run.stderr);
    }
}

pub fn identity() -> Value {
    json!({
        "sso_client_id": "SYNTHETIC_SSO",
        "service_url": "https://service.example.test/app",
        "di_client_ids": ["SYNTHETIC_DI"],
        "login_user_agent": "synthetic-login-agent/1.0",
        "api_user_agent": "synthetic-api-agent/1.0",
        "api_headers": {"X-Synthetic-App": "1"},
    })
}

/// A JWT-shaped token expiring in `seconds`.
pub fn jwt(seconds: i64) -> String {
    let exp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        .cast_signed()
        + seconds;
    format!(
        "{}.{}.sig",
        URL_SAFE_NO_PAD.encode(r#"{"alg":"none"}"#),
        URL_SAFE_NO_PAD.encode(format!(r#"{{"exp":{exp},"client_id":"SYNTHETIC_DI"}}"#))
    )
}

/// A login that works: SSO, ticket exchange, token check.
pub async fn mount_login_success(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/mobile/api/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "responseStatus": {"type": "SUCCESSFUL"},
            "serviceTicketId": "ST-synthetic",
        })))
        .mount(server)
        .await;
    mount_token(server).await;
    Mock::given(method("GET"))
        .and(path("/userprofile-service/socialProfile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "displayName": "synthetic-display-name",
            "fullName": "Synthetic Person",
        })))
        .mount(server)
        .await;
}

pub async fn mount_token(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/di-oauth2-service/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": jwt(29 * 3600),
            "refresh_token": "synthetic-refresh",
        })))
        .mount(server)
        .await;
}

/// A fixture from the library's `tests/fixtures/`.
pub fn fixture(path: &str) -> Value {
    let full = format!("{}/../tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(full).unwrap()).unwrap()
}
