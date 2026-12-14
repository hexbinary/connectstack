//! Logging in, under the login guard (ADR-0001 §5–§7).
//!
//! Every password request goes through [`Client::attempt`]: it is recorded
//! in the store before it is sent, and its outcome after, all under the
//! store's lock.

use jiff::Timestamp;
use secrecy::SecretString;

use super::Client;
use crate::auth::Login;
use crate::guard::{AttemptOutcome, CooldownReason, LoginAttempt};
use crate::{Error, SessionState};

/// How a login a person asked for ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoginStatus {
    /// Logged in; the tokens are saved.
    LoggedIn,
    /// Garmin sent a one-time code by `method` (e.g. `"email"`). Finish
    /// with [`Client::complete_mfa`] within ten minutes; the pending login
    /// is kept in the store, so that can be another process.
    MfaRequired {
        /// Where Garmin sent the code, as Garmin names it.
        method: String,
    },
}

/// What the store says about the session, without asking Garmin.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AuthStatus {
    /// Whether tokens are stored. They may still need a refresh.
    pub logged_in: bool,
    /// When the stored access token expires.
    pub expires_at: Option<Timestamp>,
    /// The last password attempt.
    pub last_login: Option<LoginAttempt>,
    /// Whether a login is waiting for its one-time code (and not expired).
    pub mfa_pending: bool,
    /// Whether the client has a password source to log in again by itself.
    pub can_log_in_unattended: bool,
    /// Until when, and why, an unattended login would be refused now.
    pub unattended_login_blocked: Option<(Timestamp, CooldownReason)>,
}

impl Client {
    /// Logs in with a password a person supplied, once.
    ///
    /// Not held back by the login guard's recent-attempt and failure waits:
    /// a person fixing a password can try at once. Inside a rate-limit
    /// block (48 hours after a 429) it is refused unless `force` is set,
    /// because trying inside Garmin's block extends it. Never retried,
    /// whatever Garmin answers.
    ///
    /// # Errors
    ///
    /// - [`Error::LoginCoolingDown`]: inside a rate-limit block.
    /// - [`Error::LoginRejected`], [`Error::LoginBlocked`],
    ///   [`Error::LoginFlowChanged`], [`Error::RateLimited`]: Garmin
    ///   refused; recorded for the guard.
    /// - [`Error::Store`]: the store failed; when it fails before the
    ///   request, nothing is sent.
    /// - [`Error::Http`], [`Error::Upstream`], [`Error::Decode`].
    pub async fn login(
        &self,
        username: &str,
        password: &SecretString,
        force: bool,
    ) -> Result<LoginStatus, Error> {
        let mut held = self.inner.tokens.lock().await;
        let store = &self.inner.store;
        let _lock = store.lock().await?;
        let mut state = store.load().await?;
        if let Some((until, reason)) =
            self.inner
                .guard
                .attended_block(state.last_login.as_ref(), Timestamp::now(), force)
        {
            return Err(Error::LoginCoolingDown { until, reason });
        }
        let status = self.attempt(&mut state, username, password).await?;
        held.clone_from(&state.tokens);
        Ok(status)
    }

    /// Finishes a login that is waiting for its one-time code. The code is
    /// sent once.
    ///
    /// # Errors
    ///
    /// - [`Error::MfaNotPending`]: no login is waiting, or it expired.
    /// - [`Error::MfaRejected`]: Garmin did not accept the code; the login
    ///   keeps waiting, so a corrected code can be sent.
    /// - [`Error::RateLimited`]: recorded for the guard; the pending login
    ///   is dropped.
    /// - [`Error::Store`], [`Error::Http`], [`Error::Upstream`].
    pub async fn complete_mfa(&self, code: &str) -> Result<(), Error> {
        let mut held = self.inner.tokens.lock().await;
        let store = &self.inner.store;
        let _lock = store.lock().await?;
        let mut state = store.load().await?;
        let Some(pending) = state.mfa.clone() else {
            return Err(Error::MfaNotPending { expired: false });
        };
        let now = Timestamp::now();
        if pending.expired(now) {
            state.mfa = None;
            store.save(&state).await?;
            return Err(Error::MfaNotPending { expired: true });
        }
        let result = self.inner.auth.complete_mfa(&pending, code).await;
        let since = state.last_login.map_or(now, |last| last.at);
        match &result {
            Ok(tokens) => {
                state.tokens = Some(tokens.clone());
                state.mfa = None;
                state.last_login = Some(LoginAttempt::new(since, AttemptOutcome::Succeeded));
            }
            Err(Error::RateLimited { .. }) => {
                state.mfa = None;
                state.last_login = Some(LoginAttempt::new(now, AttemptOutcome::RateLimited));
            }
            Err(_) => return result.map(|_| ()),
        }
        store.save(&state).await?;
        held.clone_from(&state.tokens);
        result.map(|_| ())
    }

    /// Forgets the tokens and any pending MFA login. The login guard's
    /// record is kept, so logging out and in again cannot bypass it.
    ///
    /// Garmin is not told: the tokens simply stop being used.
    ///
    /// # Errors
    ///
    /// [`Error::Store`] if the store fails.
    pub async fn logout(&self) -> Result<(), Error> {
        let mut held = self.inner.tokens.lock().await;
        let store = &self.inner.store;
        let _lock = store.lock().await?;
        let mut state = store.load().await?;
        state.tokens = None;
        state.mfa = None;
        store.save(&state).await?;
        *held = None;
        Ok(())
    }

    /// What the store says about the session. Sends nothing to Garmin.
    ///
    /// # Errors
    ///
    /// [`Error::Store`] if the store fails.
    pub async fn status(&self) -> Result<AuthStatus, Error> {
        let state = self.inner.store.load().await?;
        let now = Timestamp::now();
        Ok(AuthStatus {
            logged_in: state.tokens.is_some(),
            expires_at: state.tokens.as_ref().map(|t| t.expires_at),
            last_login: state.last_login,
            mfa_pending: state.mfa.as_ref().is_some_and(|m| !m.expired(now)),
            can_log_in_unattended: self.inner.password.is_some(),
            unattended_login_blocked: self
                .inner
                .guard
                .unattended_block(state.last_login.as_ref(), now),
        })
    }

    /// Logs in without a person, when the refresh token has died: only
    /// with a password source, and only if the guard allows. Called with
    /// the store's lock held and `state` freshly loaded.
    pub(super) async fn log_in_unattended(
        &self,
        state: &mut SessionState,
    ) -> Result<crate::TokenSet, Error> {
        let inner = &self.inner;
        let now = Timestamp::now();
        if state.mfa.as_ref().is_some_and(|m| !m.expired(now)) {
            return Err(Error::LoginRequired { mfa: true });
        }
        let Some(source) = &inner.password else {
            return Err(Error::LoginRequired { mfa: false });
        };
        if let Some((until, reason)) = inner.guard.unattended_block(state.last_login.as_ref(), now)
        {
            return Err(Error::LoginCoolingDown { until, reason });
        }

        tracing::debug!("refresh token unusable; logging in with the password source");
        // Off the async runtime: a source may block, as the Keychain does
        // while it shows its access prompt.
        let getter = source.clone();
        let password = tokio::task::spawn_blocking(move || getter.password())
            .await
            .map_err(|join| Error::PasswordUnavailable(Box::new(join)))??;
        match self.attempt(state, source.username(), &password).await? {
            LoginStatus::LoggedIn => state
                .tokens
                .clone()
                .ok_or(Error::LoginRequired { mfa: false }),
            LoginStatus::MfaRequired { .. } => Err(Error::LoginRequired { mfa: true }),
        }
    }

    /// One password request, recorded before it is sent and after it ends.
    /// The caller holds the store's lock and has checked the guard.
    async fn attempt(
        &self,
        state: &mut SessionState,
        username: &str,
        password: &SecretString,
    ) -> Result<LoginStatus, Error> {
        let store = &self.inner.store;
        let at = Timestamp::now();
        state.last_login = Some(LoginAttempt::new(at, AttemptOutcome::Pending));
        // If this save fails, nothing is sent: an attempt that is not on
        // record could be repeated by the next run.
        store.save(state).await?;

        let result = self.inner.auth.login(username, password).await;
        let outcome = match &result {
            Ok(Login::Tokens(_)) => AttemptOutcome::Succeeded,
            Ok(Login::Mfa(_)) => AttemptOutcome::MfaRequired,
            Err(Error::RateLimited { .. }) => AttemptOutcome::RateLimited,
            Err(_) => AttemptOutcome::Failed,
        };
        state.last_login = Some(LoginAttempt::new(at, outcome));
        let status = match result {
            Ok(Login::Tokens(tokens)) => {
                state.tokens = Some(tokens);
                state.mfa = None;
                Ok(LoginStatus::LoggedIn)
            }
            Ok(Login::Mfa(pending)) => {
                let method = pending.method().to_owned();
                state.mfa = Some(pending);
                Ok(LoginStatus::MfaRequired { method })
            }
            Err(err) => Err(err),
        };
        store.save(state).await?;
        tracing::debug!(?outcome, "login attempt recorded");
        status
    }
}
