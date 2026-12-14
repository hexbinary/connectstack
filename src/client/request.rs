//! Sending API requests: pacing, the bearer token, one retry after a 401,
//! and for reads one after a 429 (ADR-0001 §4, §8; ADR-0002 §6). Adapted
//! from spinstack's `client/request.rs`.

use reqwest::{Method, RequestBuilder, StatusCode};
use secrecy::ExposeSecret as _;
use serde::Serialize;
use serde::de::DeserializeOwned;
use url::Url;

use super::Client;
use crate::Error;
use crate::decode;
use crate::http::retry_after;

/// Whether a request may be repeated after a 429.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A read: repeating it changes nothing.
    Read,
    /// A write: one that may have landed is read back, never repeated
    /// (ADR-0002 §6). A 401 is still retried once: Garmin refused it
    /// before acting on it.
    Write,
}

impl Client {
    /// GETs a path on the API host and returns the JSON as it came, or
    /// `null` for an empty answer.
    ///
    /// For data connectstack has no method for. **Own data only:** the
    /// library cannot tell whose data a path reads, so do not use this to
    /// read anyone else's. `path` starts with `/`, e.g.
    /// `/userprofile-service/socialProfile`; it cannot leave the API host.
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
        let body = self
            .send(Method::GET, &url, None::<&()>, Kind::Read)
            .await?;
        if decode::is_nothing(&body) {
            return Ok(serde_json::Value::Null);
        }
        decode::json(&body)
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

    /// The API URL made of `segments`, each percent-encoded, so a value
    /// (a display name, a date) can never add a path segment of its own.
    pub(crate) fn api_path(&self, segments: &[&str], query: &[(&str, &str)]) -> Url {
        let mut url = self.inner.api_base.clone();
        url.set_query(None);
        url.set_fragment(None);
        if let Ok(mut path) = url.path_segments_mut() {
            path.clear().extend(segments);
        }
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        url
    }

    /// GETs `url` as `T`; `None` when Garmin answers with nothing (a 204,
    /// an empty body or `null`).
    pub(crate) async fn get_typed<T: DeserializeOwned>(
        &self,
        url: &Url,
    ) -> Result<Option<T>, Error> {
        let body = self.send(Method::GET, url, None::<&()>, Kind::Read).await?;
        if decode::is_nothing(&body) {
            return Ok(None);
        }
        decode::json(&body).map(Some)
    }

    /// GETs `url` as a list of `T`; an empty list when Garmin answers with
    /// nothing.
    pub(crate) async fn get_list<T: DeserializeOwned>(&self, url: &Url) -> Result<Vec<T>, Error> {
        let body = self.send(Method::GET, url, None::<&()>, Kind::Read).await?;
        if decode::is_nothing(&body) {
            return Ok(Vec::new());
        }
        decode::json(&body)
    }

    /// GETs `url` and returns the body's bytes, e.g. a file download.
    pub(crate) async fn get_bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
        self.send(Method::GET, url, None::<&()>, Kind::Read).await
    }

    /// GETs a public file from the web app's host: no token, paced, one
    /// retry after a 429.
    pub(crate) async fn get_public(&self, segments: &[&str]) -> Result<Vec<u8>, Error> {
        let mut url = self.inner.web_base.clone();
        url.set_query(None);
        if let Ok(mut path) = url.path_segments_mut() {
            path.clear().extend(segments);
        }
        let mut retried = false;
        loop {
            self.pace().await;
            let response = self.inner.http.get(url.clone()).send().await?;
            let status = response.status();
            if status.is_success() {
                return Ok(response.bytes().await?.to_vec());
            }
            if status == StatusCode::TOO_MANY_REQUESTS && !retried {
                retried = true;
                let wait = retry_after(response.headers()).unwrap_or(self.inner.retry_wait);
                if wait <= self.inner.max_retry_wait {
                    tokio::time::sleep(wait).await;
                    continue;
                }
            }
            return Err(match status {
                StatusCode::NOT_FOUND => Error::NotFound,
                StatusCode::TOO_MANY_REQUESTS => Error::RateLimited {
                    retry_after: retry_after(response.headers()),
                },
                _ => Error::Upstream {
                    status: status.as_u16(),
                },
            });
        }
    }

    /// Sends a write with an optional JSON body, never retried after a
    /// 429. Returns the body of the answer.
    pub(crate) async fn write<B: Serialize + ?Sized>(
        &self,
        method: Method,
        url: &Url,
        body: Option<&B>,
    ) -> Result<Vec<u8>, Error> {
        self.send(method, url, body, Kind::Write).await
    }

    /// Sends one request with the token, pacing and retries, and returns
    /// the body of a successful answer.
    async fn send<B: Serialize + ?Sized>(
        &self,
        method: Method,
        url: &Url,
        body: Option<&B>,
        kind: Kind,
    ) -> Result<Vec<u8>, Error> {
        let build = |http: &reqwest::Client| -> RequestBuilder {
            let request = http.request(method.clone(), url.clone());
            match body {
                Some(body) => request.json(body),
                None => request,
            }
        };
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
                    if kind == Kind::Write || retried_rate_limit || wait > self.inner.max_retry_wait
                    {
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
