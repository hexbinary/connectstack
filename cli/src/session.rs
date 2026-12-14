//! Turning the remembered settings into a session store, a password
//! source and a client (ADR-0004 §6).

use std::time::Duration;

use connectstack::store::{EncryptedFileStore, EncryptedPassword, EncryptionKey, TokenStore};
use connectstack::{Client, ClientBuilder, PasswordSource, SecretString, Url};

use crate::config::{self, Config, StoreKind};
use crate::fail::CliError;
use crate::paths::{self, Paths};

/// Keychain service names: the session and the password are separate
/// items.
#[cfg(target_os = "macos")]
const SESSION_SERVICE: &str = "connectstack session";
#[cfg(target_os = "macos")]
const PASSWORD_SERVICE: &str = "connectstack password";

/// Hidden, for tests: every Garmin host at this URL, and no pacing, so the
/// CLI's tests run against a mock server and never reach Garmin.
const TEST_BASE: &str = "CONNECTSTACK_TEST_BASE";

/// Where a remembered password lives.
pub(crate) enum Password {
    #[cfg(target_os = "macos")]
    Keychain(connectstack::store::KeychainPassword),
    Encrypted(EncryptedPassword),
}

impl Password {
    /// The password item for `config`. With `create`, a missing encryption
    /// key is generated.
    pub(crate) fn open(
        config: &Config,
        paths: &Paths,
        create: bool,
    ) -> Result<Option<Self>, CliError> {
        Ok(match config.store {
            #[cfg(target_os = "macos")]
            StoreKind::Keychain => Some(Self::Keychain(
                connectstack::store::KeychainPassword::new(PASSWORD_SERVICE, &config.username),
            )),
            #[cfg(not(target_os = "macos"))]
            StoreKind::Keychain => None,
            StoreKind::Encrypted => key(paths, create)?.map(|key| {
                Self::Encrypted(EncryptedPassword::new(
                    paths.state_dir.join("password.enc"),
                    key,
                    &config.username,
                ))
            }),
        })
    }

    pub(crate) fn save(&self, password: &SecretString) -> Result<(), CliError> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Keychain(item) => item.save(password)?,
            Self::Encrypted(file) => file.save(password)?,
        }
        Ok(())
    }

    pub(crate) fn delete(&self) -> Result<(), CliError> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Keychain(item) => item.delete()?,
            Self::Encrypted(file) => file.delete()?,
        }
        Ok(())
    }

    fn source(self) -> PasswordSource {
        match self {
            #[cfg(target_os = "macos")]
            Self::Keychain(item) => item.into(),
            Self::Encrypted(file) => file.into(),
        }
    }
}

/// The client for `config`. With `create`, a missing encryption key is
/// generated (at login).
pub(crate) fn client(config: &Config, paths: &Paths, create: bool) -> Result<Client, CliError> {
    let identity = config::identity(paths)?;
    let mut builder = Client::builder(identity);
    if let Some(base) = std::env::var(TEST_BASE).ok().filter(|v| !v.is_empty()) {
        builder = test_hosts(builder, &base)?;
    }
    if config.remember_password
        && let Some(password) = Password::open(config, paths, false)?
    {
        builder = builder.password(password.source());
    }
    match config.store {
        #[cfg(target_os = "macos")]
        StoreKind::Keychain => build(
            builder,
            connectstack::store::KeychainStore::new(
                SESSION_SERVICE,
                &config.username,
                &paths.state_dir,
            ),
        ),
        #[cfg(not(target_os = "macos"))]
        StoreKind::Keychain => Err(CliError::login_required(
            "these settings name the macOS Keychain, which this system does not have: \
             a human runs `connectstack auth login --store encrypted`",
        )),
        StoreKind::Encrypted => {
            let key = key(paths, create)?.ok_or_else(|| {
                CliError::login_required("no encryption key on this machine: not logged in here")
            })?;
            build(
                builder,
                EncryptedFileStore::new(paths.state_dir.join("session.enc"), key),
            )
        }
    }
}

fn build(builder: ClientBuilder, store: impl TokenStore + 'static) -> Result<Client, CliError> {
    Ok(builder.token_store(store).build()?)
}

fn test_hosts(builder: ClientBuilder, base: &str) -> Result<ClientBuilder, CliError> {
    let bad = |_| CliError::internal(format!("{TEST_BASE} is not a URL"));
    let base = Url::parse(base).map_err(bad)?;
    let token = base.join("/di-oauth2-service/oauth/token").map_err(bad)?;
    Ok(builder
        .sso_base(base.clone())
        .di_token_url(token)
        .api_base(base.clone())
        .web_base(base)
        .pace(Duration::ZERO)
        .retry_wait(Duration::from_millis(10)))
}

/// The default store here: the Keychain at a Mac's desktop, encrypted
/// files over ssh and elsewhere.
pub(crate) fn default_store() -> StoreKind {
    let over_ssh = std::env::var_os("SSH_CONNECTION").is_some_and(|v| !v.is_empty());
    if cfg!(target_os = "macos") && !over_ssh {
        StoreKind::Keychain
    } else {
        StoreKind::Encrypted
    }
}

/// The encryption key, from its own owner-only file.
fn key(paths: &Paths, create: bool) -> Result<Option<EncryptionKey>, CliError> {
    let path = paths.state_dir.join("key");
    match std::fs::read_to_string(&path).map(zeroize::Zeroizing::new) {
        Ok(text) => {
            let text = SecretString::from(text.trim().to_owned());
            Ok(Some(EncryptionKey::from_base64(&text)?))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if !create {
                return Ok(None);
            }
            let key = EncryptionKey::generate()?;
            let text = zeroize::Zeroizing::new(
                connectstack::ExposeSecret::expose_secret(&key.to_base64()).to_owned(),
            );
            paths::write_private(&path, text.as_bytes())
                .map_err(|err| CliError::local("saving the encryption key", &err))?;
            Ok(Some(key))
        }
        Err(err) => Err(CliError::local("reading the encryption key", &err)),
    }
}
