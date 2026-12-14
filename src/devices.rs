//! The account's devices: the list, one device's settings, and the device
//! last used.

use jiff::Timestamp;

use crate::Error;
use crate::client::Client;
use crate::ids::DeviceId;
use crate::object::record;

record!(
    /// A device registered to the account: a watch, a scale, a chest strap.
    Device,
    id: DeviceId = "deviceId"
);

impl Device {
    /// The name shown in Garmin Connect, which the owner may have changed.
    #[must_use]
    pub fn display_name(&self) -> Option<&str> {
        self.fields().text("displayName")
    }

    /// The product's name, e.g. a watch model.
    #[must_use]
    pub fn product_name(&self) -> Option<&str> {
        self.fields().text("productDisplayName")
    }

    /// Garmin's status for it, e.g. `"active"`.
    #[must_use]
    pub fn status(&self) -> Option<&str> {
        self.fields().text("deviceStatus")
    }

    /// The firmware version installed.
    #[must_use]
    pub fn firmware(&self) -> Option<&str> {
        self.fields().text("currentFirmwareVersion")
    }

    /// Whether it is the account's primary device.
    #[must_use]
    pub fn is_primary(&self) -> Option<bool> {
        self.fields().bool("primary")
    }

    /// When it was registered to the account.
    #[must_use]
    pub fn registered(&self) -> Option<Timestamp> {
        self.fields().timestamp_ms("registeredDate")
    }
}

record!(
    /// One device's settings: about 135 fields, none typed yet.
    DeviceSettings
);

record!(
    /// The device that last uploaded to the account.
    LastUsedDevice
);

impl LastUsedDevice {
    /// The device's id, as [`Device::id`] and
    /// sending a workout to a device uses it.
    #[must_use]
    pub fn device_id(&self) -> Option<DeviceId> {
        self.fields().parse("userDeviceId")
    }

    /// The device's name.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.fields().text("lastUsedDeviceName")
    }

    /// When it last uploaded.
    #[must_use]
    pub fn last_upload(&self) -> Option<Timestamp> {
        self.fields().timestamp_ms("lastUsedDeviceUploadTime")
    }
}

impl Client {
    /// The devices registered to the account.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`]; [`Error::Decode`] if a device has no valid
    /// `deviceId`.
    pub async fn devices(&self) -> Result<Vec<Device>, Error> {
        let url = self.api_path(&["device-service", "deviceregistration", "devices"], &[]);
        self.get_list(&url).await
    }

    /// One device's settings.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if the device is not the account's; otherwise as
    /// [`Client::get_json`].
    pub async fn device_settings(&self, id: DeviceId) -> Result<DeviceSettings, Error> {
        let id = id.to_string();
        let url = self.api_path(
            &[
                "device-service",
                "deviceservice",
                "device-info",
                "settings",
                &id,
            ],
            &[],
        );
        self.get_typed(&url).await?.ok_or(Error::NotFound)
    }

    /// The device that last uploaded, if any has.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn device_last_used(&self) -> Result<Option<LastUsedDevice>, Error> {
        let url = self.api_path(&["device-service", "deviceservice", "mylastused"], &[]);
        self.get_typed(&url).await
    }
}
