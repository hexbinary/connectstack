//! The live probe (ADR-0001 §9): does a plain rustls client get through
//! Garmin's login, refresh and API? **Run only by the account's owner, in
//! their own terminal, with their go-ahead each time.** Never in CI.
//!
//! It sends at most **one** password request, and none at all when the
//! session file already holds tokens or the login guard says wait. Then one
//! refresh and one API read. It prints shapes only: which step answered
//! how, token lifetimes in hours, the API answer's field names. Never a
//! token, id, name or value.
//!
//! ```sh
//! export CONNECTSTACK_IDENTITY=~/.config/connectstack/identity.json  # docs/app-identity.md
//! export CONNECTSTACK_SESSION=~/.config/connectstack/session.json    # owner-only, created
//! export GARMIN_USERNAME=you@example.com
//! # The password comes on standard input, so it is never in a command
//! # line or shell history: from a hidden prompt ...
//! read -rs PW && printf %s "$PW" | cargo run --example probe; unset PW
//! # ... or from the Keychain (in a GUI session; over ssh it answers -25308).
//! security find-generic-password -s connectstack -a "$GARMIN_USERNAME" -w | cargo run --example probe
//! ```
//!
//! With tokens already saved, no password is needed: `cargo run --example
//! probe < /dev/null`.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::io::Read as _;
use std::path::PathBuf;
use std::process::ExitCode;

use connectstack::store::FileStore;
use connectstack::{AppIdentity, Client, Error, LoginStatus, SecretString, Timestamp};

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("stopped: {err}");
            let mut source = std::error::Error::source(&*err);
            while let Some(cause) = source {
                eprintln!("  caused by: {cause}");
                source = cause.source();
            }
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let identity_path = env_path("CONNECTSTACK_IDENTITY")?;
    let identity_json = std::fs::read(&identity_path).map_err(|err| {
        format!(
            "cannot read the app identity file {} ({err}); see docs/app-identity.md",
            identity_path.display()
        )
    })?;
    let identity = AppIdentity::from_json(&identity_json)?;
    let session = env_path("CONNECTSTACK_SESSION")?;
    let client = Client::builder(identity)
        .token_store(FileStore::new(&session))
        .build()?;

    // 1. What the store says, before anything is sent.
    let status = client.status().await?;
    println!(
        "session: tokens {}, last login attempt {}",
        if status.logged_in {
            "present"
        } else {
            "absent"
        },
        status.last_login.map_or_else(
            || "none".to_owned(),
            |a| format!("{:?} {} ago", a.outcome, hours_since(a.at))
        )
    );

    // 2. At most one login, and only when the guard's strictest rule
    //    allows: the probe is never run twice within six hours.
    if status.logged_in {
        println!("login: skipped, tokens already saved");
    } else {
        if let Some((until, reason)) = status.unattended_login_blocked {
            return Err(format!("login guard: wait until {until} ({reason})").into());
        }
        let username = std::env::var("GARMIN_USERNAME").map_err(|_| "set GARMIN_USERNAME")?;
        let password = read_password()?;
        println!("login: sending one password request with plain rustls ...");
        match client.login(&username, &password, false).await {
            Ok(LoginStatus::LoggedIn) => println!("login: OK (ticket exchanged, token accepted)"),
            Ok(LoginStatus::MfaRequired { method }) => {
                println!("login: Garmin asked for a one-time code by {method}; stopping here");
                return Ok(());
            }
            Ok(other) => return Err(format!("login: unexpected outcome {other:?}").into()),
            Err(err) => {
                println!("login: refused: {}", describe(&err));
                return Err(err.into());
            }
        }
    }
    report_expiry(&client).await?;

    // 3. One refresh: the rotated tokens are saved before anything else.
    println!("refresh: sending one refresh with plain rustls ...");
    match client.refresh().await {
        Ok(()) => println!("refresh: OK"),
        Err(err) => {
            println!("refresh: failed: {}", describe(&err));
            return Err(err.into());
        }
    }
    report_expiry(&client).await?;

    // 4. One API read: its field names, never their values.
    let profile = client
        .get_json("/userprofile-service/socialProfile", &[])
        .await?;
    match profile.as_object() {
        Some(fields) => {
            let mut names: Vec<&str> = fields.keys().map(String::as_str).collect();
            names.sort_unstable();
            println!("api read: OK, {} fields: {}", names.len(), names.join(", "));
        }
        None => println!("api read: OK, not an object"),
    }
    println!("session saved to {}", session.display());
    Ok(())
}

/// The error's kind, in words that say what to do; no values.
fn describe(err: &Error) -> String {
    match err {
        Error::LoginBlocked { reason } => format!(
            "blocked before the password was checked ({reason}): TLS impersonation is likely needed (ADR-0001 §3)"
        ),
        Error::RateLimited { .. } => {
            "429: the guard now holds logins for 48 hours; do not retry".to_owned()
        }
        Error::LoginRejected => "username or password refused".to_owned(),
        other => other.to_string(),
    }
}

async fn report_expiry(client: &Client) -> Result<(), Error> {
    if let Some(at) = client.status().await?.expires_at {
        let hours = at.duration_since(Timestamp::now()).as_secs_f64() / 3600.0;
        println!("  access token expires in {hours:.1} h");
    }
    Ok(())
}

fn hours_since(at: Timestamp) -> String {
    let hours = Timestamp::now().duration_since(at).as_secs_f64() / 3600.0;
    format!("{hours:.1} h")
}

fn env_path(name: &str) -> Result<PathBuf, String> {
    let value = std::env::var(name).map_err(|_| format!("set {name}"))?;
    // `~/` is expanded here, since the variable may be set with it quoted.
    Ok(match value.strip_prefix("~/") {
        Some(rest) => {
            PathBuf::from(std::env::var("HOME").map_err(|_| "HOME is not set")?).join(rest)
        }
        None => PathBuf::from(value),
    })
}

fn read_password() -> Result<SecretString, Box<dyn std::error::Error>> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    let password = text.trim_end_matches(['\r', '\n']).to_owned();
    if password.is_empty() {
        return Err("no password on standard input".into());
    }
    Ok(SecretString::from(password))
}
