//! Failures: one JSON object on stderr and a fixed exit code (ADR-0004
//! §4). Adapted from spinstack's CLI.
//!
//! Messages come from the library's `Display`, which never carries a token,
//! password, username or response body.

use std::fmt::Display;
use std::io::Write as _;
use std::process::ExitCode;

use connectstack::{Error, StoreError};
use serde_json::{Map, Value, json};

/// The exit codes, as documented in `--help` and ADR-0004 §4.
pub(crate) mod exit {
    pub(crate) const INTERNAL: u8 = 1;
    pub(crate) const INVALID_INPUT: u8 = 2;
    pub(crate) const LOGIN_REQUIRED: u8 = 3;
    pub(crate) const COOLING_DOWN: u8 = 4;
    pub(crate) const RATE_LIMITED: u8 = 5;
    pub(crate) const NOT_FOUND: u8 = 6;
    pub(crate) const WRITE_NOT_ALLOWED: u8 = 7;
    pub(crate) const REFUSED: u8 = 8;
    pub(crate) const UPSTREAM: u8 = 9;
    pub(crate) const CHANGED: u8 = 10;
}

/// What a failed command reports.
#[derive(Debug)]
pub(crate) struct CliError {
    exit: u8,
    kind: &'static str,
    message: String,
    extra: Map<String, Value>,
}

const ASK_USER: &str = "a human runs: connectstack auth login";

impl CliError {
    pub(crate) fn new(exit: u8, kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            exit,
            kind,
            message: message.into(),
            extra: Map::new(),
        }
    }

    /// The `error` value, e.g. `not_found`.
    pub(crate) fn kind(&self) -> &'static str {
        self.kind
    }

    /// Adds a field to the JSON object.
    pub(crate) fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.extra.insert(key.to_owned(), value.into());
        self
    }

    pub(crate) fn invalid_input(flag: &str, why: impl Display) -> Self {
        Self::new(
            exit::INVALID_INPUT,
            "invalid_input",
            format!("{flag}: {why}"),
        )
        .with("flag", flag)
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::new(exit::INTERNAL, "internal", message)
    }

    /// A local file operation failed.
    pub(crate) fn local(doing: &str, err: &std::io::Error) -> Self {
        Self::new(exit::INTERNAL, "local_io", format!("{doing}: {err}"))
    }

    pub(crate) fn login_required(message: impl Into<String>) -> Self {
        Self::new(exit::LOGIN_REQUIRED, "login_required", message).with("hint", ASK_USER)
    }

    pub(crate) fn write_not_allowed(command: &str) -> Self {
        Self::new(
            exit::WRITE_NOT_ALLOWED,
            "write_not_allowed",
            format!("`{command}` writes to the account, and read-only mode is on"),
        )
        .with("hint", "stop and ask the user")
    }

    /// Prints the JSON object on stderr and returns the exit code.
    pub(crate) fn report(self) -> ExitCode {
        let mut object = Map::new();
        object.insert("error".to_owned(), json!(self.kind));
        object.insert("message".to_owned(), json!(self.message));
        object.extend(self.extra);
        let _ = writeln!(std::io::stderr().lock(), "{}", Value::Object(object));
        ExitCode::from(self.exit)
    }
}

impl From<Error> for CliError {
    fn from(err: Error) -> Self {
        let message = err.to_string();
        match err {
            Error::LoginRequired { mfa: true } => {
                Self::new(exit::LOGIN_REQUIRED, "login_required", message)
                    .with("mfa", true)
                    .with(
                        "hint",
                        "Garmin sent a one-time code: a human runs \
                         `connectstack auth mfa --code CODE` within ten minutes",
                    )
            }
            Error::LoginRequired { .. } | Error::MfaNotPending { .. } => {
                Self::login_required(message)
            }
            Error::MfaRejected => Self::new(exit::LOGIN_REQUIRED, "mfa_rejected", message).with(
                "hint",
                "check the code and run `connectstack auth mfa` again",
            ),
            Error::PasswordUnavailable(_) => {
                Self::new(exit::LOGIN_REQUIRED, "password_unavailable", message)
                    .with("hint", ASK_USER)
            }
            Error::LoginCoolingDown { until, reason } => {
                Self::new(exit::COOLING_DOWN, "login_cooling_down", message)
                    .with("until", until.to_string())
                    .with("reason", reason.to_string())
                    .with(
                        "hint",
                        "never retry before `until`: repeated logins get the account blocked",
                    )
            }
            Error::RateLimited { retry_after } => {
                let err = Self::new(exit::RATE_LIMITED, "rate_limited", message)
                    .with("hint", "wait, then retry a read once; never retry a write");
                match retry_after {
                    Some(wait) => err.with("retry_after_s", wait.as_secs()),
                    None => err,
                }
            }
            Error::NotFound => Self::new(exit::NOT_FOUND, "not_found", message),
            Error::InvalidRequest { .. } => {
                Self::new(exit::INVALID_INPUT, "invalid_input", message)
            }
            Error::NotReflected {
                expected,
                found,
                undo,
            } => {
                let err = Self::new(exit::REFUSED, "not_reflected", message)
                    .with("expected", expected)
                    .with("found", found);
                match undo.and_then(|u| serde_json::to_value(*u).ok()) {
                    Some(undo) => err.with("undo", undo).with(
                        "hint",
                        "read the state again; to revert, save `undo` and run \
                         `connectstack undo --from FILE`",
                    ),
                    None => err,
                }
            }
            Error::LoginRejected => {
                Self::new(exit::REFUSED, "login_rejected", message).with("hint", ASK_USER)
            }
            Error::LoginBlocked { reason } => Self::new(exit::REFUSED, "login_blocked", message)
                .with("reason", reason)
                .with("hint", "do not retry; report it"),
            Error::Http(_) => Self::new(exit::UPSTREAM, "network", message),
            Error::Upstream { status } => {
                Self::new(exit::UPSTREAM, "upstream", message).with("status", status)
            }
            Error::Decode { path } => Self::new(exit::CHANGED, "decode", message)
                .with("path", path)
                .with("hint", "Garmin changed a response; report it"),
            Error::Archive { reason } => {
                Self::new(exit::CHANGED, "archive", message).with("reason", reason)
            }
            Error::LoginFlowChanged { step } => {
                Self::new(exit::CHANGED, "login_flow_changed", message).with("step", step)
            }
            Error::InvalidIdentity { .. } => Self::new(exit::INVALID_INPUT, "identity", message)
                .with("hint", "see docs/app-identity.md"),
            Error::Store(store) => Self::from(store),
            _ => Self::internal(message),
        }
    }
}

impl From<StoreError> for CliError {
    fn from(err: StoreError) -> Self {
        let message = format!("session store: {err}");
        #[cfg(target_os = "macos")]
        if let StoreError::Backend(source) = &err
            && let Some(keychain) = source.downcast_ref::<connectstack::store::KeychainError>()
        {
            let err =
                Self::new(exit::LOGIN_REQUIRED, "keychain", message).with("code", keychain.code);
            // errSecInteractionNotAllowed: no login session to unlock it.
            return if keychain.code == -25308 {
                err.with(
                    "hint",
                    "the Keychain is locked: no desktop login session (over ssh?). \
                     Run from the desktop, or a human runs: \
                     connectstack auth login --store encrypted",
                )
            } else {
                err.with("hint", ASK_USER)
            };
        }
        match err {
            StoreError::Corrupt => {
                Self::new(exit::LOGIN_REQUIRED, "store_unreadable", message).with("hint", ASK_USER)
            }
            _ => Self::internal(message),
        }
    }
}

/// A command line clap could not parse: help and version print normally;
/// anything else is an `invalid_input` error.
pub(crate) fn from_clap(err: &clap::Error) -> ExitCode {
    use clap::error::ErrorKind;
    match err.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
            let _ = write!(std::io::stdout().lock(), "{err}");
            ExitCode::SUCCESS
        }
        ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand | ErrorKind::MissingSubcommand => {
            CliError::new(
                exit::INVALID_INPUT,
                "invalid_input",
                "a command is needed: see `connectstack --help`",
            )
            .report()
        }
        _ => {
            let mut text = err.to_string();
            if is_auth() {
                text = redact_values(err, text);
            }
            let first = text.lines().next().unwrap_or("invalid command line");
            CliError::new(
                exit::INVALID_INPUT,
                "invalid_input",
                first.trim_start_matches("error: "),
            )
            .with("usage", text.trim_end())
            .report()
        }
    }
}

/// Whether this command line is an `auth` command, where a stray word may
/// be the password typed in the wrong place.
fn is_auth() -> bool {
    std::env::args_os().skip(1).any(|a| a == "auth")
}

/// Clap quotes what it could not parse; at `auth` that can be the
/// password, so the values go, the flag names stay.
fn redact_values(err: &clap::Error, mut text: String) -> String {
    use clap::error::{ContextKind, ContextValue};
    for kind in [ContextKind::InvalidArg, ContextKind::InvalidValue] {
        if let Some(ContextValue::String(value)) = err.get(kind)
            && !value.is_empty()
            && !(kind == ContextKind::InvalidArg && value.starts_with('-'))
        {
            text = text.replace(value.as_str(), "<redacted>");
        }
    }
    text
}
