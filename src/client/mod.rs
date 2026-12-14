//! The API client: Garmin Connect with the session lifecycle, the login
//! guard, pacing and retries handled for the caller (ADR-0001 §4–§8).
//!
//! ```no_run
//! use connectstack::store::FileStore;
//! use connectstack::{AppIdentity, Client, PasswordSource, SecretString};
//!
//! # async fn example() -> Result<(), connectstack::Error> {
//! // The values Garmin's apps identify themselves with: see
//! // docs/app-identity.md.
//! let identity = AppIdentity::from_json(&std::fs::read("identity.json").unwrap())?;
//! let client = Client::builder(identity)
//!     .token_store(FileStore::new("session.json"))
//!     // Optional: lets the client log in again by itself when the refresh
//!     // token dies, within the login guard's limits. Without it, that is
//!     // `Error::LoginRequired`.
//!     .password(PasswordSource::new("user@example.com", || {
//!         Ok(SecretString::from(std::env::var("GARMIN_PASSWORD")?))
//!     }))
//!     .build()?;
//!
//! let profile = client.get_json("/userprofile-service/socialProfile", &[]).await?;
//! # Ok(())
//! # }
//! ```

mod login;
mod password;
pub(crate) mod request;
mod tokens;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, OnceCell};
use url::Url;

pub use login::{AuthStatus, LoginStatus};
pub use password::PasswordSource;

use crate::auth::Authenticator;
use crate::guard::LoginGuard;
use crate::hosts::Hosts;
use crate::store::{MemoryStore, TokenStore};
use crate::{AppIdentity, Error, TokenSet};

const DEFAULT_PACE: Duration = Duration::from_millis(500);
const DEFAULT_RETRY_WAIT: Duration = Duration::from_secs(60);
const DEFAULT_MAX_RETRY_WAIT: Duration = Duration::from_secs(120);
/// `garminconnect` refreshes 15 minutes before expiry; so does this.
const DEFAULT_REFRESH_MARGIN: Duration = Duration::from_secs(15 * 60);
/// API calls include FIT downloads, which can be large.
const API_TIMEOUT: Duration = Duration::from_secs(60);

/// A client for Garmin Connect, logged in through its session store.
///
/// Cloning is cheap and clones share everything: the session, pacing, the
/// request count. Share one client across tasks rather than building
/// several, so pacing and refreshes stay coordinated.
///
/// The client loads the session from its store on first use, refreshes the
/// tokens shortly before they expire (one refresh at a time, under the
/// store's lock), and saves the rotated tokens before using them. A 401
/// leads to one refresh and one retry; a 429 to one retry after the wait
/// Garmin asks for. When the refresh token dies, it logs in again with the
/// [`PasswordSource`], if it has one and the [`LoginGuard`] allows.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

pub(crate) struct Inner {
    auth: Authenticator,
    http: reqwest::Client,
    api_base: Url,
    web_base: Url,
    store: Box<dyn TokenStore>,
    password: Option<PasswordSource>,
    /// The tokens in use. Held across a refresh or login, so concurrent
    /// requests wait for it and share the result.
    tokens: Mutex<Option<TokenSet>>,
    /// When the last request was sent, for pacing.
    last_request: Mutex<Option<tokio::time::Instant>>,
    /// API requests sent, retries included.
    requests: std::sync::atomic::AtomicU64,
    pace: Duration,
    retry_wait: Duration,
    max_retry_wait: Duration,
    refresh_margin: Duration,
    guard: LoginGuard,
    /// The account's display name, read from its social profile once.
    pub(crate) display_name: OnceCell<String>,
}

impl Client {
    /// Starts building a client. `identity` carries the values Garmin's
    /// apps identify themselves with, which the caller supplies (ADR-0001
    /// §10).
    #[must_use]
    pub fn builder(identity: AppIdentity) -> ClientBuilder {
        ClientBuilder {
            identity,
            store: None,
            password: None,
            hosts: Hosts::default(),
            pace: DEFAULT_PACE,
            retry_wait: DEFAULT_RETRY_WAIT,
            max_retry_wait: DEFAULT_MAX_RETRY_WAIT,
            refresh_margin: DEFAULT_REFRESH_MARGIN,
            guard: LoginGuard::default(),
        }
    }

    /// The shared state, for the domain modules' `impl Client` blocks.
    pub(crate) fn inner(&self) -> &Inner {
        &self.inner
    }

    /// How many API requests this client (and its clones) has sent, retries
    /// included. Logins and token refreshes are not counted.
    #[must_use]
    pub fn requests_made(&self) -> u64 {
        self.inner
            .requests
            .load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("api_base", &self.inner.api_base.as_str())
            .field("password", &self.inner.password)
            .finish_non_exhaustive()
    }
}

/// Configures a [`Client`]. Made by [`Client::builder`].
pub struct ClientBuilder {
    identity: AppIdentity,
    store: Option<Box<dyn TokenStore>>,
    password: Option<PasswordSource>,
    hosts: Hosts,
    pace: Duration,
    retry_wait: Duration,
    max_retry_wait: Duration,
    refresh_margin: Duration,
    guard: LoginGuard,
}

impl ClientBuilder {
    /// Where the session is kept between runs. Default: a [`MemoryStore`],
    /// which forgets it at exit, login guard included; most programs want a
    /// [`FileStore`](crate::store::FileStore), an encrypted or Keychain
    /// store, or their own.
    #[must_use]
    pub fn token_store(mut self, store: impl TokenStore + 'static) -> Self {
        self.store = Some(Box::new(store));
        self
    }

    /// Lets the client log in again by itself when the refresh token is
    /// refused, within the login guard's limits. Without one, that is
    /// [`Error::LoginRequired`].
    #[must_use]
    pub fn password(mut self, source: PasswordSource) -> Self {
        self.password = Some(source);
        self
    }

    /// The SSO host. Default `https://sso.garmin.com`. For tests against a
    /// mock server.
    #[must_use]
    pub fn sso_base(mut self, url: Url) -> Self {
        self.hosts.sso = url;
        self
    }

    /// The DI token endpoint. Default Garmin's. For tests against a mock
    /// server.
    #[must_use]
    pub fn di_token_url(mut self, url: Url) -> Self {
        self.hosts.di_token = url;
        self
    }

    /// The API host; only its scheme, host and port are used. Default
    /// `https://connectapi.garmin.com`. For tests against a mock server.
    #[must_use]
    pub fn api_base(mut self, url: Url) -> Self {
        self.hosts.api = url;
        self
    }

    /// The web app's host, for public files such as the exercise catalog.
    /// Default `https://connect.garmin.com`. For tests against a mock
    /// server.
    #[must_use]
    pub fn web_base(mut self, url: Url) -> Self {
        self.hosts.web = url;
        self
    }

    /// The least time between two API requests. Default 500 ms.
    #[must_use]
    pub fn pace(mut self, pace: Duration) -> Self {
        self.pace = pace;
        self
    }

    /// How long to wait before retrying a 429 that has no `Retry-After`.
    /// Default 60 s.
    #[must_use]
    pub fn retry_wait(mut self, wait: Duration) -> Self {
        self.retry_wait = wait;
        self
    }

    /// The longest wait the client accepts before retrying a 429; a longer
    /// `Retry-After` is returned at once as [`Error::RateLimited`]. Default
    /// 120 s.
    #[must_use]
    pub fn max_retry_wait(mut self, wait: Duration) -> Self {
        self.max_retry_wait = wait;
        self
    }

    /// How long before expiry the access token is refreshed. Default
    /// 15 minutes.
    #[must_use]
    pub fn refresh_margin(mut self, margin: Duration) -> Self {
        self.refresh_margin = margin;
        self
    }

    /// The login guard's waits. Default [`LoginGuard::default`]; they can
    /// only be lengthened.
    #[must_use]
    pub fn login_guard(mut self, guard: LoginGuard) -> Self {
        self.guard = guard;
        self
    }

    /// Builds the client. Nothing is requested yet: the session is loaded
    /// on the first call that needs it.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidIdentity`]: the identity is unusable.
    /// - [`Error::Http`]: the HTTP client cannot be built (no usable TLS
    ///   configuration on this system).
    pub fn build(self) -> Result<Client, Error> {
        let http = reqwest::Client::builder()
            .default_headers(self.identity.api_headers()?)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(API_TIMEOUT)
            .build()?;
        let api_base = self.hosts.api.clone();
        let web_base = self.hosts.web.clone();
        let auth = Authenticator::new(self.identity, self.hosts)?;
        Ok(Client {
            inner: Arc::new(Inner {
                auth,
                http,
                api_base,
                web_base,
                store: self
                    .store
                    .unwrap_or_else(|| Box::new(MemoryStore::default())),
                password: self.password,
                tokens: Mutex::new(None),
                last_request: Mutex::new(None),
                requests: std::sync::atomic::AtomicU64::new(0),
                pace: self.pace,
                retry_wait: self.retry_wait,
                max_retry_wait: self.max_retry_wait,
                refresh_margin: self.refresh_margin,
                guard: self.guard,
                display_name: OnceCell::new(),
            }),
        })
    }
}

impl fmt::Debug for ClientBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientBuilder")
            .field("api_base", &self.hosts.api.as_str())
            .field("pace", &self.pace)
            .finish_non_exhaustive()
    }
}
