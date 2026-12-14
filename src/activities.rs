//! Activities: recorded sessions, their details, splits and exercise sets,
//! and the original file (ADR-0002 §4, §5, §8).

use crate::Error;
use crate::client::Client;
use crate::ids::ActivityId;

impl Client {
    /// The activity's original upload as Garmin serves it: a zip archive
    /// holding the FIT file the device recorded.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if there is no such activity on this account;
    /// otherwise as [`Client::get_json`].
    pub async fn original_zip(&self, id: ActivityId) -> Result<Vec<u8>, Error> {
        let id = id.to_string();
        let url = self.api_path(&["download-service", "files", "activity", &id], &[]);
        self.get_bytes(&url).await
    }
}
