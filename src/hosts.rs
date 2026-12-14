//! Garmin's hosts. Defaults with overrides, so tests point the client at a
//! mock server. These are public addresses, not app identifiers.

use url::Url;

/// The SSO host the login and MFA step go to.
pub(crate) const SSO: &str = "https://sso.garmin.com";
/// The DI OAuth 2 token endpoint: ticket exchange and refresh.
pub(crate) const DI_TOKEN: &str = "https://diauth.garmin.com/di-oauth2-service/oauth/token";
/// The API host.
pub(crate) const API: &str = "https://connectapi.garmin.com";
/// The web app's host, which serves public files such as the exercise
/// catalog.
pub(crate) const WEB: &str = "https://connect.garmin.com";
/// The OAuth 2 grant type for exchanging an SSO service ticket: a protocol
/// name, not an app identifier.
pub(crate) const SERVICE_TICKET_GRANT: &str =
    "https://connectapi.garmin.com/di-oauth2-service/oauth/grant/service_ticket";

/// Parses one of the URL constants in this crate. They are fixed strings,
/// checked by the `constants_parse` test, so this cannot fail at runtime.
#[allow(clippy::expect_used)]
pub(crate) fn constant_url(s: &str) -> Url {
    Url::parse(s).expect("URL constant is valid")
}

/// Where each part of Garmin lives.
#[derive(Debug, Clone)]
pub(crate) struct Hosts {
    pub(crate) sso: Url,
    pub(crate) di_token: Url,
    pub(crate) api: Url,
    pub(crate) web: Url,
}

impl Default for Hosts {
    fn default() -> Self {
        Self {
            sso: constant_url(SSO),
            di_token: constant_url(DI_TOKEN),
            api: constant_url(API),
            web: constant_url(WEB),
        }
    }
}

impl Hosts {
    /// `path` on the SSO host, e.g. `/mobile/api/login`.
    pub(crate) fn sso_endpoint(&self, path: &str) -> Url {
        let mut url = self.sso.clone();
        url.set_path(path);
        url.set_query(None);
        url
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_parse() {
        let hosts = Hosts::default();
        assert_eq!(
            hosts.sso_endpoint("/mobile/api/login").as_str(),
            "https://sso.garmin.com/mobile/api/login"
        );
        constant_url(SERVICE_TICKET_GRANT);
        assert_eq!(hosts.api.host_str(), Some("connectapi.garmin.com"));
        assert_eq!(hosts.di_token.host_str(), Some("diauth.garmin.com"));
    }
}
