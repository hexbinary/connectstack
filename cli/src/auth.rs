//! `auth login | mfa | status | refresh | logout` (ADR-0004 §6).

use std::io::{IsTerminal as _, Read as _};

use connectstack::{AppIdentity, LoginStatus, SecretString};
use serde_json::{Value, json};

use crate::args::AuthCommand;
use crate::config::{Config, StoreKind};
use crate::fail::{CliError, exit};
use crate::output::Output;
use crate::paths::{self, Paths};
use crate::session::{self, Password};

pub(crate) async fn run(command: AuthCommand, paths: &Paths, out: &Output) -> Result<(), CliError> {
    match command {
        AuthCommand::Login {
            identity,
            username,
            password_stdin,
            remember,
            store,
            force,
        } => {
            login(
                paths,
                out,
                Login {
                    identity,
                    username,
                    password_stdin,
                    remember,
                    store,
                    force,
                },
            )
            .await
        }
        AuthCommand::Mfa { code, code_stdin } => mfa(paths, out, code, code_stdin).await,
        AuthCommand::Status => status(paths, out).await,
        AuthCommand::Refresh => {
            let config = configured(paths)?;
            let client = session::client(&config, paths, false)?;
            client.refresh().await?;
            out.object(&report(&config, &client.status().await?));
            Ok(())
        }
        AuthCommand::Logout { forget_password } => logout(paths, out, forget_password).await,
    }
}

struct Login {
    identity: Option<std::path::PathBuf>,
    username: Option<String>,
    password_stdin: bool,
    remember: bool,
    store: Option<StoreKind>,
    force: bool,
}

async fn login(paths: &Paths, out: &Output, args: Login) -> Result<(), CliError> {
    if let Some(file) = &args.identity {
        let bytes = std::fs::read(file)
            .map_err(|err| CliError::local("reading the identity file", &err))?;
        // Checked before it is kept.
        AppIdentity::from_json(&bytes)?;
        paths::write_private(&paths.identity_file(), &bytes)
            .map_err(|err| CliError::local("saving the identity", &err))?;
    }
    let previous = Config::load(paths)?;
    // Everything missing is named at once, as flags of this command.
    let mut missing = Vec::new();
    if args.identity.is_none() && !paths.identity_file().exists() {
        missing.push("--identity FILE (the app identity: docs/app-identity.md)");
    }
    if args.username.is_none() && previous.is_none() {
        missing.push("--username EMAIL (your Garmin sign-in email)");
    }
    if !missing.is_empty() {
        let flag = if missing[0].starts_with("--identity") {
            "--identity"
        } else {
            "--username"
        };
        return Err(CliError::invalid_input(
            flag,
            format!("needed the first time: {}", missing.join(", ")),
        ));
    }
    let username = args
        .username
        .or_else(|| previous.as_ref().map(|c| c.username.clone()))
        .ok_or_else(|| CliError::invalid_input("--username", "needed the first time"))?;
    let store = args
        .store
        .or_else(|| previous.as_ref().map(|c| c.store))
        .unwrap_or_else(session::default_store);
    let config = Config {
        username: username.clone(),
        store,
        remember_password: args.remember
            || previous
                .as_ref()
                .is_some_and(|c| c.remember_password && c.username == username),
        read_only: previous.as_ref().is_some_and(|c| c.read_only),
    };
    // Built before the password is read, so a locked Keychain or a missing
    // identity fails first.
    let client = session::client(&config, paths, true)?;
    client.status().await?;
    let password = read_password(args.password_stdin)?;
    config.save(paths)?;

    let outcome = client.login(&username, &password, args.force).await;
    // A password Garmin did not refuse is worth keeping; a refused one
    // is not.
    if args.remember
        && outcome.is_ok()
        && let Some(item) = Password::open(&config, paths, true)?
    {
        item.save(&password)?;
    }
    if let LoginStatus::MfaRequired { method } = outcome? {
        return Err(CliError::new(
            exit::LOGIN_REQUIRED,
            "login_required",
            format!("Garmin sent a one-time code by {method}"),
        )
        .with("mfa", true)
        .with("method", method)
        .with(
            "hint",
            "run `connectstack auth mfa --code CODE` within ten minutes",
        ));
    }
    out.object(&report(&config, &client.status().await?));
    Ok(())
}

async fn mfa(
    paths: &Paths,
    out: &Output,
    code: Option<String>,
    code_stdin: bool,
) -> Result<(), CliError> {
    let config = configured(paths)?;
    let code = match code {
        Some(code) => code,
        None if code_stdin => read_stdin("the code")?,
        None => return Err(CliError::invalid_input("--code", "give the code")),
    };
    let client = session::client(&config, paths, false)?;
    client.complete_mfa(code.trim()).await?;
    out.object(&report(&config, &client.status().await?));
    Ok(())
}

async fn status(paths: &Paths, out: &Output) -> Result<(), CliError> {
    let Some(config) = Config::load(paths)? else {
        out.object(&json!({
            "logged_in": false,
            "configured": false,
            "hint": "a human runs: connectstack auth login --identity FILE --username EMAIL",
        }));
        return Ok(());
    };
    let client = session::client(&config, paths, false)?;
    out.object(&report(&config, &client.status().await?));
    Ok(())
}

async fn logout(paths: &Paths, out: &Output, forget_password: bool) -> Result<(), CliError> {
    let mut config = configured(paths)?;
    if let Ok(client) = session::client(&config, paths, false) {
        client.logout().await?;
    }
    if forget_password {
        if let Some(item) = Password::open(&config, paths, false)? {
            item.delete()?;
        }
        config.remember_password = false;
        config.save(paths)?;
    }
    out.object(&json!({
        "logged_out": true,
        "password_remembered": config.remember_password,
    }));
    Ok(())
}

fn configured(paths: &Paths) -> Result<Config, CliError> {
    Config::load(paths)?.ok_or_else(|| CliError::login_required("not logged in on this machine"))
}

/// What `auth status` and a successful login print. No token, no
/// password, no username.
fn report(config: &Config, status: &connectstack::AuthStatus) -> Value {
    let blocked = status
        .unattended_login_blocked
        .map(|(until, reason)| json!({ "until": until.to_string(), "reason": reason }));
    json!({
        "logged_in": status.logged_in,
        "expires_at": status.expires_at.map(|t| t.to_string()),
        "store": config.store.name(),
        "password_remembered": config.remember_password,
        "mfa_pending": status.mfa_pending,
        "last_login": status.last_login.map(|a| json!({
            "at": a.at.to_string(),
            "outcome": a.outcome,
        })),
        "unattended_login_blocked": blocked,
        "read_only": config.read_only,
    })
}

/// The password: from standard input with `--password-stdin`, otherwise
/// from a prompt without echo, which needs a terminal.
fn read_password(from_stdin: bool) -> Result<SecretString, CliError> {
    if from_stdin {
        return read_stdin("the password").map(SecretString::from);
    }
    if !std::io::stdin().is_terminal() {
        return Err(CliError::invalid_input(
            "--password-stdin",
            "no terminal to ask at: pass the password on standard input with --password-stdin",
        ));
    }
    let text = rpassword::prompt_password("Garmin password: ")
        .map_err(|err| CliError::local("reading the password", &err))?;
    if text.is_empty() {
        return Err(CliError::invalid_input("password", "empty"));
    }
    Ok(SecretString::from(text))
}

/// One line from standard input, without its line ending.
fn read_stdin(what: &str) -> Result<String, CliError> {
    let mut text = zeroize::Zeroizing::new(String::new());
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|err| CliError::local(&format!("reading {what}"), &err))?;
    let line = text.trim_end_matches(['\r', '\n']).to_owned();
    if line.is_empty() {
        return Err(CliError::invalid_input(
            "stdin",
            format!("no {what} on standard input"),
        ));
    }
    Ok(line)
}
