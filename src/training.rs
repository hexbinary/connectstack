//! Training metrics: readiness, training status, VO2 max, and heart-rate
//! zones.

use jiff::Timestamp;

use crate::Error;
use crate::client::Client;
use crate::date::{Date, DateRange};
use crate::object::{Fields, record};

record!(
    /// Training readiness at one moment of a day. Garmin computes it
    /// several times a day (on waking, after activities).
    TrainingReadiness
);

impl TrainingReadiness {
    /// The day.
    #[must_use]
    pub fn date(&self) -> Option<Date> {
        self.fields().date("calendarDate")
    }

    /// When it was computed.
    #[must_use]
    pub fn at(&self) -> Option<Timestamp> {
        self.fields().gmt("timestamp")
    }

    /// The score, 0 to 100.
    #[must_use]
    pub fn score(&self) -> Option<i64> {
        self.fields().int("score")
    }

    /// Garmin's level, e.g. `"HIGH"`.
    #[must_use]
    pub fn level(&self) -> Option<&str> {
        self.fields().text("level")
    }

    /// Recovery time remaining, in minutes.
    #[must_use]
    pub fn recovery_minutes(&self) -> Option<i64> {
        self.fields().int("recoveryTime")
    }
}

record!(
    /// Training status, training load balance and acclimation, as of a day,
    /// per recording device.
    TrainingStatus
);

impl TrainingStatus {
    /// The latest status for each device that records it, keyed in
    /// Garmin's answer by device id.
    pub fn latest(&self) -> impl Iterator<Item = Fields<'_>> {
        self.fields()
            .object("mostRecentTrainingStatus")
            .and_then(|s| s.get("latestTrainingStatusData"))
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flat_map(|by_device| by_device.values())
            .filter_map(|v| v.as_object().map(Fields::from_map))
    }

    /// The primary training device's status phrase, e.g.
    /// `"PRODUCTIVE_1"`, falling back to the first device's.
    #[must_use]
    pub fn status_phrase(&self) -> Option<&str> {
        let mut latest: Vec<Fields<'_>> = self.latest().collect();
        latest.sort_by_key(|f| !f.bool("primaryTrainingDevice").unwrap_or(false));
        latest.first()?.text("trainingStatusFeedbackPhrase")
    }
}

record!(
    /// VO2 max and fitness age for one day.
    MaxMetrics
);

impl MaxMetrics {
    /// The day.
    #[must_use]
    pub fn date(&self) -> Option<Date> {
        self.fields().object("generic")?.date("calendarDate")
    }

    /// Running (generic) VO2 max, with Garmin's decimals.
    #[must_use]
    pub fn vo2_max(&self) -> Option<f64> {
        let generic = self.fields().object("generic")?;
        generic
            .float("vo2MaxPreciseValue")
            .or_else(|| generic.float("vo2MaxValue"))
    }

    /// Cycling VO2 max, with Garmin's decimals.
    #[must_use]
    pub fn cycling_vo2_max(&self) -> Option<f64> {
        let cycling = self.fields().object("cycling")?;
        cycling
            .float("vo2MaxPreciseValue")
            .or_else(|| cycling.float("vo2MaxValue"))
    }
}

record!(
    /// Heart-rate zones for one sport (`"DEFAULT"`, `"RUNNING"`,
    /// `"CYCLING"`, ...).
    HrZones
);

impl HrZones {
    /// The sport they apply to.
    #[must_use]
    pub fn sport(&self) -> Option<&str> {
        self.fields().text("sport")
    }

    /// How the zones are set, e.g. `"HR_RESERVE"` or `"LACTATE_THRESHOLD"`.
    #[must_use]
    pub fn method(&self) -> Option<&str> {
        self.fields().text("trainingMethod")
    }

    /// The lower bound of zones 1 to 5, in beats per minute.
    #[must_use]
    pub fn floors(&self) -> [Option<i64>; 5] {
        let f = self.fields();
        [
            f.int("zone1Floor"),
            f.int("zone2Floor"),
            f.int("zone3Floor"),
            f.int("zone4Floor"),
            f.int("zone5Floor"),
        ]
    }

    /// The maximum heart rate the zones use.
    #[must_use]
    pub fn max_heart_rate(&self) -> Option<i64> {
        self.fields().int("maxHeartRateUsed")
    }

    /// The resting heart rate the zones use.
    #[must_use]
    pub fn resting_heart_rate(&self) -> Option<i64> {
        self.fields().int("restingHeartRateUsed")
    }

    /// The lactate threshold heart rate the zones use.
    #[must_use]
    pub fn lactate_threshold(&self) -> Option<i64> {
        self.fields().int("lactateThresholdHeartRateUsed")
    }
}

impl Client {
    /// The day's training readiness, every time Garmin computed it.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn training_readiness(&self, date: Date) -> Result<Vec<TrainingReadiness>, Error> {
        let day = date.to_string();
        let url = self.api_path(
            &["metrics-service", "metrics", "trainingreadiness", &day],
            &[],
        );
        self.get_list(&url).await
    }

    /// Training status as of the day.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn training_status(&self, date: Date) -> Result<Option<TrainingStatus>, Error> {
        let day = date.to_string();
        let url = self.api_path(
            &[
                "metrics-service",
                "metrics",
                "trainingstatus",
                "aggregated",
                &day,
            ],
            &[],
        );
        self.get_typed(&url).await
    }

    /// VO2 max for each day in `range` that has one.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn max_metrics(&self, range: DateRange) -> Result<Vec<MaxMetrics>, Error> {
        let (start, end) = (range.start().to_string(), range.end().to_string());
        let url = self.api_path(
            &[
                "metrics-service",
                "metrics",
                "maxmet",
                "daily",
                &start,
                &end,
            ],
            &[],
        );
        self.get_list(&url).await
    }

    /// Heart-rate zones, one entry per sport.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn hr_zones(&self) -> Result<Vec<HrZones>, Error> {
        let url = self.api_path(&["biometric-service", "heartRateZones"], &[]);
        self.get_list(&url).await
    }
}
