//! The remembered settings, `config.json`. Not secret (no password, no
//! token), but personal, so owner-only. The app identity is kept beside it
//! as `identity.json` (ADR-0001 §10).

use clap::ValueEnum;
use connectstack::AppIdentity;
use serde::{Deserialize, Serialize};

use crate::fail::CliError;
use crate::paths::{self, Paths};

/// Where the session (and a remembered password) are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub(crate) enum StoreKind {
    /// The macOS Keychain. Needs a desktop login session: over ssh it
    /// answers -25308.
    Keychain,
    /// Encrypted files, their key in a separate owner-only file. Works
    /// over ssh and on Linux (ADR-0004 §6).
    Encrypted,
}

impl StoreKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Keychain => "keychain",
            Self::Encrypted => "encrypted",
        }
    }
}

/// No `Debug`: nothing prints the username by accident.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Config {
    pub(crate) username: String,
    pub(crate) store: StoreKind,
    /// Whether the password is kept for unattended re-login.
    #[serde(default)]
    pub(crate) remember_password: bool,
    /// Refuse every write (ADR-0004 §7), for an agent meant only to look.
    /// Set by hand in the file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) read_only: bool,
}

impl Config {
    /// The settings, or `None` before the first `auth login`.
    pub(crate) fn load(paths: &Paths) -> Result<Option<Self>, CliError> {
        let path = paths.config_file();
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(CliError::local("reading the settings", &err)),
        };
        serde_json::from_str(&text).map(Some).map_err(|err| {
            CliError::new(
                1,
                "config",
                format!("{} is not valid: {err}", path.display()),
            )
        })
    }

    pub(crate) fn save(&self, paths: &Paths) -> Result<(), CliError> {
        let mut text = serde_json::to_string_pretty(self)
            .map_err(|err| CliError::internal(format!("encoding the settings: {err}")))?;
        text.push('\n');
        paths::write_private(&paths.config_file(), text.as_bytes())
            .map_err(|err| CliError::local("saving the settings", &err))
    }
}

/// The app identity kept in the settings directory.
pub(crate) fn identity(paths: &Paths) -> Result<AppIdentity, CliError> {
    let path = paths.identity_file();
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(CliError::login_required(
                "no app identity: a human runs `connectstack auth login --identity FILE` \
                 (docs/app-identity.md)",
            ));
        }
        Err(err) => return Err(CliError::local("reading the app identity", &err)),
    };
    Ok(AppIdentity::from_json(&bytes)?)
}
