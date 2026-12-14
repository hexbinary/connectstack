//! The few cookies the MFA step needs, kept for the SSO host's origin.
//!
//! Garmin's SSO sets session cookies on the login answer and expects them
//! back with the MFA code. That is all the cookie handling connectstack
//! needs, so this replaces a general-purpose jar (and the dozen crates
//! behind one). Adapted from spinstack's `auth/cookies.rs`. Cookies are
//! only ever sent back to the origin that set them; `Domain` and `Path` are
//! ignored, which is safe because nothing leaves that origin.

use reqwest::Response;
use reqwest::header::{HeaderValue, SET_COOKIE};
use secrecy::{ExposeSecret as _, SecretString};
use url::{Origin, Url};
use zeroize::Zeroizing;

/// Cookies for one origin, by name.
pub(crate) struct CookieJar {
    origin: Origin,
    cookies: Vec<(String, SecretString)>,
}

impl CookieJar {
    /// A jar for `base`'s origin, holding `cookies`.
    pub(crate) fn new(base: &Url, cookies: Vec<(String, SecretString)>) -> Self {
        Self {
            origin: base.origin(),
            cookies,
        }
    }

    /// The cookies, to keep them past this process.
    pub(crate) fn into_cookies(self) -> Vec<(String, SecretString)> {
        self.cookies
    }

    /// Takes the `Set-Cookie` headers of a response from the jar's origin.
    pub(crate) fn absorb(&mut self, response: &Response) {
        if response.url().origin() != self.origin {
            return;
        }
        for header in response.headers().get_all(SET_COOKIE) {
            if let Ok(header) = header.to_str() {
                self.set(header);
            }
        }
    }

    /// Applies one `Set-Cookie` value. A cookie set empty or expired with
    /// `Max-Age=0` or less is removed.
    fn set(&mut self, header: &str) {
        let mut parts = header.split(';');
        let Some((name, value)) = parts.next().and_then(|pair| pair.split_once('=')) else {
            return;
        };
        let (name, value) = (name.trim(), value.trim().trim_matches('"'));
        if name.is_empty() {
            return;
        }
        let expired = parts.any(|attribute| {
            attribute.split_once('=').is_some_and(|(key, age)| {
                key.trim().eq_ignore_ascii_case("max-age")
                    && age.trim().parse::<i64>().is_ok_and(|age| age <= 0)
            })
        });
        self.cookies.retain(|(existing, _)| existing != name);
        if !expired && !value.is_empty() {
            self.cookies
                .push((name.to_owned(), SecretString::from(value)));
        }
    }

    /// The `Cookie` header to send with a request to `url`, if any.
    pub(crate) fn header_for(&self, url: &Url) -> Option<HeaderValue> {
        if url.origin() != self.origin || self.cookies.is_empty() {
            return None;
        }
        let joined = Zeroizing::new(
            self.cookies
                .iter()
                .map(|(name, value)| format!("{name}={}", value.expose_secret()))
                .collect::<Vec<_>>()
                .join("; "),
        );
        let mut header = HeaderValue::from_str(&joined).ok()?;
        header.set_sensitive(true);
        Some(header)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jar() -> CookieJar {
        CookieJar::new(
            &Url::parse("https://sso.example.test/mobile/api/login").unwrap(),
            Vec::new(),
        )
    }

    fn header(jar: &CookieJar, url: &str) -> Option<String> {
        jar.header_for(&Url::parse(url).unwrap())
            .map(|value| value.to_str().unwrap().to_owned())
    }

    #[test]
    fn keeps_name_and_value_and_ignores_attributes() {
        let mut jar = jar();
        jar.set("SESSION=abc; Path=/; HttpOnly; Secure; SameSite=None");
        jar.set("other=\"s%3Axyz\"; Path=/; Max-Age=3600");
        assert_eq!(
            header(&jar, "https://sso.example.test/mobile/api/mfa/verifyCode").as_deref(),
            Some("SESSION=abc; other=s%3Axyz")
        );
    }

    #[test]
    fn a_later_cookie_replaces_and_an_expired_one_removes() {
        let mut jar = jar();
        jar.set("a=1");
        jar.set("b=2");
        jar.set("a=3");
        jar.set("b=gone; Max-Age=0");
        assert_eq!(
            header(&jar, "https://sso.example.test/").as_deref(),
            Some("a=3")
        );
        jar.set("a=; Path=/");
        assert_eq!(header(&jar, "https://sso.example.test/"), None);
    }

    #[test]
    fn cookies_never_go_to_another_origin() {
        let mut jar = jar();
        jar.set("SESSION=abc");
        assert!(header(&jar, "https://sso.example.test/x").is_some());
        assert_eq!(header(&jar, "https://api.example.test/x"), None);
        assert_eq!(header(&jar, "http://sso.example.test/x"), None);
        assert_eq!(header(&jar, "https://sso.example.test:8443/x"), None);
    }

    #[test]
    fn kept_cookies_round_trip_and_the_header_is_sensitive() {
        let mut jar = jar();
        jar.set("SESSION=abc");
        let base = Url::parse("https://sso.example.test/").unwrap();
        let again = CookieJar::new(&base, jar.into_cookies());
        assert!(again.header_for(&base).unwrap().is_sensitive());
    }
}
