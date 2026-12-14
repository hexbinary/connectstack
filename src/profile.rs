//! Who the account is: its social profile (whose display name other
//! requests need) and its settings.

use crate::Error;
use crate::client::Client;
use crate::object::record;

record!(
    /// The account's public-facing profile.
    ///
    /// Garmin puts the display name in the path of several wellness
    /// requests; the client reads it from here, once, and never takes one
    /// as a parameter (ADR-0002 §3).
    SocialProfile
);

impl SocialProfile {
    /// The name Garmin uses in URL paths for this account.
    #[must_use]
    pub fn display_name(&self) -> Option<&str> {
        self.fields().text("displayName").filter(|n| !n.is_empty())
    }

    /// The account holder's name, as shown in Garmin Connect.
    #[must_use]
    pub fn full_name(&self) -> Option<&str> {
        self.fields().text("fullName")
    }
}

record!(
    /// The account's settings: units, formats, physical data, sleep
    /// times, mostly under `userData`.
    UserSettings
);

impl Client {
    /// The account's social profile.
    ///
    /// # Errors
    ///
    /// [`Error::Decode`] naming `displayName` if it has none, since other
    /// requests depend on it; otherwise as [`Client::get_json`].
    pub async fn social_profile(&self) -> Result<SocialProfile, Error> {
        let url = self.api_path(&["userprofile-service", "socialProfile"], &[]);
        let missing = || Error::Decode {
            path: "displayName".to_owned(),
        };
        let profile: SocialProfile = self.get_typed(&url).await?.ok_or_else(missing)?;
        let name = profile.display_name().ok_or_else(missing)?;
        // Remember it for the requests that need it.
        let _ = self.inner().display_name.set(name.to_owned());
        Ok(profile)
    }

    /// The account's settings.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`]; [`Error::Decode`] for an empty answer.
    pub async fn user_settings(&self) -> Result<UserSettings, Error> {
        let url = self.api_path(
            &["userprofile-service", "userprofile", "user-settings"],
            &[],
        );
        self.get_typed(&url).await?.ok_or(Error::Decode {
            path: String::new(),
        })
    }

    /// The account's display name, fetched once per client.
    pub(crate) async fn display_name(&self) -> Result<String, Error> {
        if let Some(name) = self.inner().display_name.get() {
            return Ok(name.clone());
        }
        self.social_profile().await?;
        self.inner()
            .display_name
            .get()
            .cloned()
            .ok_or(Error::Decode {
                path: "displayName".to_owned(),
            })
    }
}
