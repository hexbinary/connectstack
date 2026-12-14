//! Sending API requests: pacing, the bearer token, one retry after a 401
//! and one after a 429 (ADR-0001 §4, §8). Adapted from spinstack's
//! `client/request.rs`.

use reqwest::{RequestBuilder, StatusCode};
use secrecy::ExposeSecret as _;
use url::Url;

use super::Client;
use crate::Error;
use crate::http::retry_after;

impl Client {
    /// GETs a path on the API host and returns the JSON as it came.
    ///
    /// For data connectstack has no method for yet. `path` starts with
    /// `/`, e.g. `/userprofile-service/socialProfile`; it cannot leave the
    /// API host.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidRequest`]: `path` is not a path on the API host.
    /// - [`Error::LoginRequired`], [`Error::LoginCoolingDown`]: no usable
    ///   token, and no login allowed now.
    /// - [`Error::NotFound`], [`Error::RateLimited`], [`Error::Upstream`],
    ///   [`Error::Http`]: the request failed.
    /// - [`Error::Decode`]: the response is not JSON.
    /// - [`Error::Store`]: the session store failed.
    pub async fn get_json(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<serde_json::Value, Error> {
        let mut url = self.api_url(path)?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let body = self.send(|http| http.get(url.clone())).await?;
        if body.is_empty() {
            // Garmin answers 204 where a day has no data.
            return Ok(serde_json::Value::Null);
        }
        crate::decode::json(&body)
    }

    /// `path` on the API host. Refuses anything that would leave it.
    pub(crate) fn api_url(&self, path: &str) -> Result<Url, Error> {
        if !path.starts_with('/') || path.starts_with("//") {
            return Err(Error::InvalidRequest {
                reason: "path must start with a single `/`",
            });
        }
        if path.contains(['?', '#']) {
            return Err(Error::InvalidRequest {
                reason: "pass query parameters separately, not in the path",
            });
        }
        let base = &self.inner.api_base;
        let url = base.join(path).map_err(|_| Error::InvalidRequest {
            reason: "path is not a valid URL path",
        })?;
        if url.origin() != base.origin() {
            return Err(Error::InvalidRequest {
                reason: "path leaves the API host",
            });
        }
        Ok(url)
    }

    /// Sends the request `build` makes, with the token, pacing and retries.
    /// `build` runs again for each attempt.
    pub(crate) async fn send(
        &self,
        build: impl Fn(&reqwest::Client) -> RequestBuilder,
    ) -> Result<Vec<u8>, Error> {
        let mut renewed = false;
        let mut retried_rate_limit = false;
        loop {
            let token = self.access_token().await?;
            self.pace().await;
            self.inner
                .requests
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            // `bearer_auth` marks the header sensitive, so it is never
            // logged by reqwest or hyper.
            let response = build(&self.inner.http)
                .bearer_auth(token.expose_secret())
                .send()
                .await?;
            let status = response.status();
            if status.is_success() {
                return Ok(response.bytes().await?.to_vec());
            }
            match status {
                StatusCode::UNAUTHORIZED if !renewed => {
                    renewed = true;
                    tracing::debug!("401 from the API; renewing the tokens and retrying once");
                    self.renew_after_rejection(&token).await?;
                }
                StatusCode::UNAUTHORIZED => return Err(Error::LoginRequired { mfa: false }),
                StatusCode::NOT_FOUND => return Err(Error::NotFound),
                StatusCode::TOO_MANY_REQUESTS => {
                    let retry_after = retry_after(response.headers());
                    let wait = retry_after.unwrap_or(self.inner.retry_wait);
                    if retried_rate_limit || wait > self.inner.max_retry_wait {
                        return Err(Error::RateLimited { retry_after });
                    }
                    retried_rate_limit = true;
                    tracing::debug!(
                        wait_ms = wait.as_millis(),
                        "429 from the API; retrying once"
                    );
                    tokio::time::sleep(wait).await;
                }
                _ => {
                    return Err(Error::Upstream {
                        status: status.as_u16(),
                    });
                }
            }
        }
    }

    /// Waits until at least the configured pace has passed since the last
    /// request. The lock is held while waiting, so requests go out one at a
    /// time, in order.
    async fn pace(&self) {
        let mut last = self.inner.last_request.lock().await;
        if let Some(at) = *last {
            tokio::time::sleep_until(at + self.inner.pace).await;
        }
        *last = Some(tokio::time::Instant::now());
    }
}
