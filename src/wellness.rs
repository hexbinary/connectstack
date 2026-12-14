//! Daily wellness: the day's summary, sleep, HRV, body battery, stress,
//! heart rate, and weigh-ins.
//!
//! Days are the account's local calendar days. A day without data is
//! `None` (Garmin answers 204 or `null`), not an error.

use jiff::Timestamp;

use crate::client::Client;
use crate::date::{Date, DateRange};
use crate::object::{Fields, record};
use crate::series::{Sample, pairs};
use crate::{Error, Object};

record!(
    /// The day's totals: steps, calories, heart rate, stress, body battery,
    /// intensity minutes (about 95 fields).
    DailySummary
);

impl DailySummary {
    /// The day.
    #[must_use]
    pub fn date(&self) -> Option<Date> {
        self.fields().date("calendarDate")
    }

    /// Steps taken.
    #[must_use]
    pub fn steps(&self) -> Option<i64> {
        self.fields().int("totalSteps")
    }

    /// Distance covered, in metres.
    #[must_use]
    pub fn distance_meters(&self) -> Option<f64> {
        self.fields().float("totalDistanceMeters")
    }

    /// Resting heart rate, in beats per minute.
    #[must_use]
    pub fn resting_heart_rate(&self) -> Option<i64> {
        self.fields().int("restingHeartRate")
    }

    /// Lowest and highest heart rate of the day.
    #[must_use]
    pub fn heart_rate_range(&self) -> (Option<i64>, Option<i64>) {
        (
            self.fields().int("minHeartRate"),
            self.fields().int("maxHeartRate"),
        )
    }

    /// Average stress level, 0 to 100.
    #[must_use]
    pub fn average_stress(&self) -> Option<i64> {
        self.fields().int("averageStressLevel")
    }

    /// Body battery's lowest and highest values of the day.
    #[must_use]
    pub fn body_battery_range(&self) -> (Option<i64>, Option<i64>) {
        (
            self.fields().int("bodyBatteryLowestValue"),
            self.fields().int("bodyBatteryHighestValue"),
        )
    }

    /// Total calories burned, in kilocalories.
    #[must_use]
    pub fn total_kilocalories(&self) -> Option<f64> {
        self.fields().float("totalKilocalories")
    }

    /// Active calories, in kilocalories.
    #[must_use]
    pub fn active_kilocalories(&self) -> Option<f64> {
        self.fields().float("activeKilocalories")
    }

    /// Moderate and vigorous intensity minutes.
    #[must_use]
    pub fn intensity_minutes(&self) -> (Option<i64>, Option<i64>) {
        (
            self.fields().int("moderateIntensityMinutes"),
            self.fields().int("vigorousIntensityMinutes"),
        )
    }

    /// Seconds asleep.
    #[must_use]
    pub fn sleeping_seconds(&self) -> Option<i64> {
        self.fields().int("sleepingSeconds")
    }
}

record!(
    /// A night's sleep: the summary (`dailySleepDTO`), stages, scores, and
    /// the night's heart rate, HRV, stress, body battery and `SpO2` series.
    Sleep
);

impl Sleep {
    /// The night's summary object, where most of the typed values are.
    #[must_use]
    pub fn summary(&self) -> Option<Fields<'_>> {
        self.fields().object("dailySleepDTO")
    }

    /// The calendar day the sleep is filed under (the day it ended).
    #[must_use]
    pub fn date(&self) -> Option<Date> {
        self.summary()?.date("calendarDate")
    }

    /// When sleep started.
    #[must_use]
    pub fn start(&self) -> Option<Timestamp> {
        self.summary()?.timestamp_ms("sleepStartTimestampGMT")
    }

    /// When sleep ended.
    #[must_use]
    pub fn end(&self) -> Option<Timestamp> {
        self.summary()?.timestamp_ms("sleepEndTimestampGMT")
    }

    /// Seconds asleep.
    #[must_use]
    pub fn sleep_seconds(&self) -> Option<i64> {
        self.summary()?.int("sleepTimeSeconds")
    }

    /// Seconds in deep, light and REM sleep, and awake.
    #[must_use]
    pub fn stage_seconds(&self) -> SleepStages {
        let summary = self.summary();
        let get = |name| summary.and_then(|s| s.int(name));
        SleepStages {
            deep: get("deepSleepSeconds"),
            light: get("lightSleepSeconds"),
            rem: get("remSleepSeconds"),
            awake: get("awakeSleepSeconds"),
        }
    }

    /// The overall sleep score, 0 to 100.
    #[must_use]
    pub fn score(&self) -> Option<i64> {
        self.summary()?
            .object("sleepScores")?
            .object("overall")?
            .int("value")
    }

    /// Resting heart rate during the night.
    #[must_use]
    pub fn resting_heart_rate(&self) -> Option<i64> {
        self.fields().int("restingHeartRate")
    }

    /// Average overnight HRV, in milliseconds.
    #[must_use]
    pub fn average_overnight_hrv(&self) -> Option<f64> {
        self.fields().float("avgOvernightHrv")
    }
}

/// Seconds in each sleep stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct SleepStages {
    /// Deep sleep.
    pub deep: Option<i64>,
    /// Light sleep.
    pub light: Option<i64>,
    /// REM sleep.
    pub rem: Option<i64>,
    /// Awake during the sleep window.
    pub awake: Option<i64>,
}

record!(
    /// A night's heart-rate variability: the summary, baseline and the
    /// five-minute readings.
    Hrv
);

impl Hrv {
    /// The summary object.
    #[must_use]
    pub fn summary(&self) -> Option<Fields<'_>> {
        self.fields().object("hrvSummary")
    }

    /// Last night's average, in milliseconds.
    #[must_use]
    pub fn last_night_average(&self) -> Option<i64> {
        self.summary()?.int("lastNightAvg")
    }

    /// The seven-day average, in milliseconds.
    #[must_use]
    pub fn weekly_average(&self) -> Option<i64> {
        self.summary()?.int("weeklyAvg")
    }

    /// Garmin's status, e.g. `"BALANCED"`.
    #[must_use]
    pub fn status(&self) -> Option<&str> {
        self.summary()?.text("status")
    }

    /// How many readings the night has.
    #[must_use]
    pub fn reading_count(&self) -> usize {
        self.fields().objects("hrvReadings").count()
    }
}

record!(
    /// One day's body battery: charged, drained, its events and readings.
    BodyBatteryDay
);

impl BodyBatteryDay {
    /// The day.
    #[must_use]
    pub fn date(&self) -> Option<Date> {
        self.fields().date("date")
    }

    /// How much it charged.
    #[must_use]
    pub fn charged(&self) -> Option<i64> {
        self.fields().int("charged")
    }

    /// How much it drained.
    #[must_use]
    pub fn drained(&self) -> Option<i64> {
        self.fields().int("drained")
    }

    /// The day's readings, 0 to 100.
    #[must_use]
    pub fn samples(&self) -> Vec<Sample> {
        pairs(self.fields(), "bodyBatteryValuesArray")
    }
}

record!(
    /// One day's stress: the average, the maximum, and the readings.
    Stress
);

impl Stress {
    /// The day.
    #[must_use]
    pub fn date(&self) -> Option<Date> {
        self.fields().date("calendarDate")
    }

    /// Average stress level, 0 to 100.
    #[must_use]
    pub fn average(&self) -> Option<i64> {
        self.fields().int("avgStressLevel")
    }

    /// Highest stress level.
    #[must_use]
    pub fn max(&self) -> Option<i64> {
        self.fields().int("maxStressLevel")
    }

    /// The readings, 0 to 100; Garmin's negative codes (off wrist, during
    /// activity) are `None`.
    #[must_use]
    pub fn samples(&self) -> Vec<Sample> {
        pairs(self.fields(), "stressValuesArray")
    }
}

record!(
    /// One day's heart rate: resting, range and the readings.
    HeartRates
);

impl HeartRates {
    /// The day.
    #[must_use]
    pub fn date(&self) -> Option<Date> {
        self.fields().date("calendarDate")
    }

    /// Resting heart rate.
    #[must_use]
    pub fn resting(&self) -> Option<i64> {
        self.fields().int("restingHeartRate")
    }

    /// The seven-day average resting heart rate.
    #[must_use]
    pub fn resting_seven_day_average(&self) -> Option<i64> {
        self.fields().int("lastSevenDaysAvgRestingHeartRate")
    }

    /// Lowest and highest of the day.
    #[must_use]
    pub fn range(&self) -> (Option<i64>, Option<i64>) {
        (
            self.fields().int("minHeartRate"),
            self.fields().int("maxHeartRate"),
        )
    }

    /// The readings, in beats per minute.
    #[must_use]
    pub fn samples(&self) -> Vec<Sample> {
        pairs(self.fields(), "heartRateValues")
    }
}

record!(
    /// Weigh-ins over a range of days, grouped by day.
    WeighIns
);

impl WeighIns {
    /// Every weigh-in in the range, oldest day first as Garmin lists them.
    pub fn entries(&self) -> impl Iterator<Item = WeighIn<'_>> {
        self.fields()
            .objects("dailyWeightSummaries")
            .flat_map(|day| day.objects("allWeightMetrics"))
            .map(WeighIn)
    }
}

/// One weigh-in, borrowed from [`WeighIns`].
#[derive(Debug, Clone, Copy)]
pub struct WeighIn<'a>(Fields<'a>);

impl<'a> WeighIn<'a> {
    /// Every field.
    #[must_use]
    pub fn fields(self) -> Fields<'a> {
        self.0
    }

    /// The day it is filed under.
    #[must_use]
    pub fn date(self) -> Option<Date> {
        self.0.date("calendarDate")
    }

    /// When it was taken.
    #[must_use]
    pub fn at(self) -> Option<Timestamp> {
        self.0.timestamp_ms("timestampGMT")
    }

    /// Weight in kilograms (Garmin stores grams).
    #[must_use]
    pub fn weight_kg(self) -> Option<f64> {
        self.0.float("weight").map(|grams| grams / 1000.0)
    }

    /// Body mass index.
    #[must_use]
    pub fn bmi(self) -> Option<f64> {
        self.0.float("bmi")
    }

    /// Body fat, in percent.
    #[must_use]
    pub fn body_fat_percent(self) -> Option<f64> {
        self.0.float("bodyFat")
    }

    /// Where it came from, e.g. `"INDEX_SCALE"` or `"MANUAL"`.
    #[must_use]
    pub fn source(self) -> Option<&'a str> {
        self.0.text("sourceType")
    }
}

impl Client {
    /// The day's summary.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`]; the display name is read from the social
    /// profile on first use.
    pub async fn daily_summary(&self, date: Date) -> Result<Option<DailySummary>, Error> {
        let name = self.display_name().await?;
        let day = date.to_string();
        let url = self.api_path(
            &["usersummary-service", "usersummary", "daily", &name],
            &[("calendarDate", &day)],
        );
        self.get_typed(&url).await
    }

    /// The night's sleep, filed under the day it ended.
    ///
    /// # Errors
    ///
    /// As [`Client::daily_summary`].
    pub async fn sleep(&self, date: Date) -> Result<Option<Sleep>, Error> {
        let name = self.display_name().await?;
        let day = date.to_string();
        let url = self.api_path(
            &["wellness-service", "wellness", "dailySleepData", &name],
            &[("date", &day), ("nonSleepBufferMinutes", "60")],
        );
        self.get_typed(&url).await
    }

    /// The night's HRV.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn hrv(&self, date: Date) -> Result<Option<Hrv>, Error> {
        let day = date.to_string();
        let url = self.api_path(&["hrv-service", "hrv", &day], &[]);
        self.get_typed(&url).await
    }

    /// Body battery for each day in `range`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn body_battery(&self, range: DateRange) -> Result<Vec<BodyBatteryDay>, Error> {
        let (start, end) = (range.start().to_string(), range.end().to_string());
        let url = self.api_path(
            &[
                "wellness-service",
                "wellness",
                "bodyBattery",
                "reports",
                "daily",
            ],
            &[("startDate", &start), ("endDate", &end)],
        );
        self.get_list(&url).await
    }

    /// The day's stress.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn stress(&self, date: Date) -> Result<Option<Stress>, Error> {
        let day = date.to_string();
        let url = self.api_path(&["wellness-service", "wellness", "dailyStress", &day], &[]);
        self.get_typed(&url).await
    }

    /// The day's heart rate.
    ///
    /// # Errors
    ///
    /// As [`Client::daily_summary`].
    pub async fn heart_rates(&self, date: Date) -> Result<Option<HeartRates>, Error> {
        let name = self.display_name().await?;
        let day = date.to_string();
        let url = self.api_path(
            &["wellness-service", "wellness", "dailyHeartRate", &name],
            &[("date", &day)],
        );
        self.get_typed(&url).await
    }

    /// Weigh-ins in `range`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn weigh_ins(&self, range: DateRange) -> Result<WeighIns, Error> {
        let (start, end) = (range.start().to_string(), range.end().to_string());
        let url = self.api_path(
            &["weight-service", "weight", "range", &start, &end],
            &[("includeAll", "true")],
        );
        let found: Option<WeighIns> = self.get_typed(&url).await?;
        Ok(found.unwrap_or_else(|| WeighIns(Object::default())))
    }
}
