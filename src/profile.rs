//! Who the account is: its social profile (whose display name other
//! requests need) and its settings.

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::client::Client;
use crate::decode::impl_extra;
use crate::unmodelled::Unmodelled;

/// The account's public-facing profile.
///
/// Garmin puts the display name in the path of several wellness requests;
/// the client reads it from here, once, and never takes one as a
/// parameter (ADR-0002 §3).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SocialProfile {
    /// The name Garmin uses in URL paths for this account.
    pub display_name: String,
    /// The account holder's name, as shown in Garmin Connect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_name: Option<String>,
    /// Fields connectstack does not model.
    #[serde(flatten)]
    pub extra: Unmodelled,
}
impl_extra!(SocialProfile);

/// The account's settings: units, formats, physical data, sleep times.
/// Nothing is typed yet; every field is in `extra`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct UserSettings {
    /// Every field, as Garmin sent it.
    #[serde(flatten)]
    pub extra: Unmodelled,
}
impl_extra!(UserSettings);

impl Client {
    /// The account's social profile.
    ///
    /// # Errors
    ///
    /// [`Error::Decode`] if it has no display name; otherwise as
    /// [`Client::get_json`].
    pub async fn social_profile(&self) -> Result<SocialProfile, Error> {
        let url = self.api_path(&["userprofile-service", "socialProfile"], &[]);
        let profile: SocialProfile = self.get_typed(&url).await?.ok_or(Error::Decode {
            path: "displayName".to_owned(),
        })?;
        // Remember it for the requests that need it.
        let _ = self.inner().display_name.set(profile.display_name.clone());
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
    #[expect(dead_code, reason = "used by the wellness module, ADR-0002 §10 step 3")]
    pub(crate) async fn display_name(&self) -> Result<String, Error> {
        if let Some(name) = self.inner().display_name.get() {
            return Ok(name.clone());
        }
        let profile = self.social_profile().await?;
        if profile.display_name.is_empty() {
            return Err(Error::Decode {
                path: "displayName".to_owned(),
            });
        }
        Ok(profile.display_name)
    }
}
