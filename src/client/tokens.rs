//! The token lifecycle (ADR-0001 §4–§5): load on first use, refresh before
//! expiry, save before use, log in again when a password source and the
//! login guard allow. Adapted from spinstack's `client/tokens.rs`.

use jiff::Timestamp;
use secrecy::{ExposeSecret as _, SecretString};

use super::Client;
use crate::{Error, StoreError, TokenSet};

impl Client {
    /// An access token that is not about to expire, refreshing (or logging
    /// in) first if needed.
    pub(super) async fn access_token(&self) -> Result<SecretString, Error> {
        let mut held = self.inner.tokens.lock().await;
        if held.is_none() {
            held.clone_from(&self.inner.store.load().await?.tokens);
        }
        if let Some(tokens) = held.as_ref()
            && !tokens.expires_within(Timestamp::now(), self.inner.refresh_margin)
        {
            return Ok(tokens.access_token.clone());
        }
        Ok(self.renew(&mut held, None).await?.access_token)
    }

    /// Refreshes the tokens now, whatever their expiry, and saves the
    /// rotated set. For checking that a refresh works; the client refreshes
    /// by itself when it needs to.
    ///
    /// # Errors
    ///
    /// As any call needing a token: [`Error::LoginRequired`] when there
    /// are no tokens or the refresh token is refused and no unattended
    /// login is possible, [`Error::LoginCoolingDown`], [`Error::Store`],
    /// [`Error::RateLimited`], [`Error::Http`].
    pub async fn refresh(&self) -> Result<(), Error> {
        let mut held = self.inner.tokens.lock().await;
        held.clone_from(&self.inner.store.load().await?.tokens);
        if held.is_none() {
            return Err(Error::LoginRequired { mfa: false });
        }
        self.renew(&mut held, None).await.map(|_| ())
    }

    /// After Garmin answered 401 to `rejected`: renews the tokens, unless
    /// a concurrent request already did.
    pub(super) async fn renew_after_rejection(&self, rejected: &SecretString) -> Result<(), Error> {
        let mut held = self.inner.tokens.lock().await;
        let already_renewed = held
            .as_ref()
            .is_some_and(|tokens| !same_access(&tokens.access_token, rejected));
        if !already_renewed {
            self.renew(&mut held, Some(rejected)).await?;
        }
        Ok(())
    }

    /// Replaces the held tokens with working ones, under the store's lock.
    ///
    /// The work runs in its own task, so it finishes even if the caller's
    /// future is dropped half way (a timeout around a call, say): Garmin
    /// retires the old refresh token the moment it answers, and a rotated
    /// token that is never saved logs the user out. The task holds the
    /// store's lock throughout, so a caller arriving meanwhile waits for it
    /// and then finds the saved result in the store.
    async fn renew(
        &self,
        held: &mut Option<TokenSet>,
        rejected: Option<&SecretString>,
    ) -> Result<TokenSet, Error> {
        let client = self.clone();
        let mine = held.clone();
        let rejected = rejected.cloned();
        let task = tokio::spawn(async move { client.renew_locked(mine, rejected.as_ref()).await });
        let (fresh, saved) = match task.await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(err)) => {
                // Whatever was held is no good; the next call starts again
                // from the store, which the task kept up to date.
                *held = None;
                return Err(err);
            }
            Err(join) if join.is_panic() => std::panic::resume_unwind(join.into_panic()),
            Err(join) => return Err(StoreError::Io(std::io::Error::other(join)).into()),
        };
        // Kept in memory even if saving failed: Garmin has already retired
        // the old tokens.
        *held = Some(fresh.clone());
        saved?;
        Ok(fresh)
    }

    /// The body of [`Client::renew`], run in its own task.
    ///
    /// Re-reads the store first: another process sharing it may have
    /// renewed the tokens already, and its refresh token is then the only
    /// one that still works. Otherwise refreshes, or logs in again when the
    /// refresh token is refused, and saves the result before returning it.
    /// Returns the new tokens with the outcome of saving them.
    async fn renew_locked(
        &self,
        mine: Option<TokenSet>,
        rejected: Option<&SecretString>,
    ) -> Result<(TokenSet, Result<(), Error>), Error> {
        let inner = &self.inner;
        let _lock = inner.store.lock().await?;
        let mut state = inner.store.load().await?;

        if let Some(stored) = state.tokens.as_ref() {
            let renewed_elsewhere = mine
                .as_ref()
                .is_none_or(|mine| !same_access(&mine.access_token, &stored.access_token));
            let not_rejected =
                rejected.is_none_or(|rejected| !same_access(&stored.access_token, rejected));
            if renewed_elsewhere
                && not_rejected
                && !stored.expires_within(Timestamp::now(), inner.refresh_margin)
            {
                tracing::debug!("using tokens another process renewed");
                return Ok((stored.clone(), Ok(())));
            }
        }

        // The store's copy carries the newest refresh token, if it has one.
        let Some(current) = state.tokens.clone().or(mine) else {
            // Never logged in, or logged out: a login attempt saves its own
            // result.
            return Ok((self.log_in_unattended(&mut state).await?, Ok(())));
        };
        let fresh = match inner.auth.refresh(&current).await {
            Err(Error::LoginRequired { .. }) => {
                tracing::debug!("refresh token refused");
                // Dead tokens are dropped, so status shows the truth and
                // later runs do not spend a request refreshing them.
                state.tokens = None;
                inner.store.save(&state).await?;
                return Ok((self.log_in_unattended(&mut state).await?, Ok(())));
            }
            other => other?,
        };
        state.tokens = Some(fresh.clone());
        let saved = inner.store.save(&state).await.map_err(Error::from);
        if saved.is_ok() {
            tracing::debug!(expires_at = %fresh.expires_at, "tokens renewed and saved");
        }
        Ok((fresh, saved))
    }
}

fn same_access(a: &SecretString, b: &SecretString) -> bool {
    a.expose_secret() == b.expose_secret()
}
