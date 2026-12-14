//! Activities: recorded sessions, their details, splits and exercise sets,
//! and the original file (ADR-0002 §4, §5, §8).

use jiff::Timestamp;
use jiff::civil::DateTime;

use std::fmt;

use reqwest::Method;

use crate::Error;
use crate::client::Client;
use crate::date::DateRange;
use crate::ids::{ActivityId, DeviceId};
use crate::object::{Fields, record};
use crate::write::{Undo, Written, first_difference, not_reflected};

/// Most pages [`Client::activities_between`] reads before giving up:
/// 10,000 activities at 100 a page. A server that never sends an empty
/// page must not keep a client busy for ever.
const MAX_PAGES: u32 = 100;
const PAGE_SIZE: u32 = 100;

record!(
    /// An activity as the activity list shows it: name, type, start,
    /// totals (about 100 fields).
    ActivitySummary,
    id: ActivityId = "activityId"
);

impl ActivitySummary {
    /// Its name.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.fields().text("activityName")
    }

    /// Garmin's type key, e.g. `"running"` or `"strength_training"`.
    #[must_use]
    pub fn type_key(&self) -> Option<&str> {
        self.fields().object("activityType")?.text("typeKey")
    }

    /// When it started.
    #[must_use]
    pub fn start(&self) -> Option<Timestamp> {
        self.fields().gmt("startTimeGMT")
    }

    /// When it started, in the local time where it was recorded.
    #[must_use]
    pub fn start_local(&self) -> Option<DateTime> {
        self.fields().local("startTimeLocal")
    }

    /// How long it lasted, in seconds (timer time, pauses excluded).
    #[must_use]
    pub fn duration_seconds(&self) -> Option<f64> {
        self.fields().float("duration")
    }

    /// Distance, in metres.
    #[must_use]
    pub fn distance_meters(&self) -> Option<f64> {
        self.fields().float("distance")
    }

    /// Average heart rate.
    #[must_use]
    pub fn average_heart_rate(&self) -> Option<f64> {
        self.fields().float("averageHR")
    }

    /// Calories, in kilocalories.
    #[must_use]
    pub fn calories(&self) -> Option<f64> {
        self.fields().float("calories")
    }

    /// The device that recorded it.
    #[must_use]
    pub fn device_id(&self) -> Option<DeviceId> {
        self.fields().parse("deviceId")
    }
}

/// Which activities to list: one page, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ActivityQuery {
    /// How many to skip.
    pub start: u32,
    /// How many to return; Garmin's web app asks for 20.
    pub limit: u32,
    /// Only those started within these days.
    pub range: Option<DateRange>,
    /// Only this parent type, e.g. `"running"`; see
    /// [`ActivityQuery::of_type`].
    pub activity_type: Option<String>,
}

impl Default for ActivityQuery {
    fn default() -> Self {
        Self {
            start: 0,
            limit: 20,
            range: None,
            activity_type: None,
        }
    }
}

impl ActivityQuery {
    /// The newest `limit` activities.
    #[must_use]
    pub fn latest(limit: u32) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    /// Only those started within `range`.
    #[must_use]
    pub fn within(mut self, range: DateRange) -> Self {
        self.range = Some(range);
        self
    }

    /// Only this type. Garmin filters by **parent** type keys only
    /// (`"running"`, `"cycling"`, `"fitness_equipment"`, ...): a child key
    /// such as `"strength_training"` is refused with HTTP 400. To find
    /// those, list by parent and check [`ActivitySummary::type_key`].
    #[must_use]
    pub fn of_type(mut self, activity_type: impl Into<String>) -> Self {
        self.activity_type = Some(activity_type.into());
        self
    }

    /// Skip the first `start`.
    #[must_use]
    pub fn skip(mut self, start: u32) -> Self {
        self.start = start;
        self
    }
}

record!(
    /// One activity in full: type, event, metadata, summary, time zone.
    Activity,
    id: ActivityId = "activityId"
);

impl Activity {
    /// Its name.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.fields().text("activityName")
    }

    /// Garmin's type key, e.g. `"running"`.
    #[must_use]
    pub fn type_key(&self) -> Option<&str> {
        self.fields().object("activityTypeDTO")?.text("typeKey")
    }

    /// The summary object, where the totals are.
    #[must_use]
    pub fn summary(&self) -> Option<Fields<'_>> {
        self.fields().object("summaryDTO")
    }

    /// When it started.
    #[must_use]
    pub fn start(&self) -> Option<Timestamp> {
        self.summary()?.gmt("startTimeGMT")
    }

    /// When it started, in the local time where it was recorded.
    #[must_use]
    pub fn start_local(&self) -> Option<DateTime> {
        self.summary()?.local("startTimeLocal")
    }

    /// The time zone it was recorded in, e.g. `"America/Toronto"`.
    #[must_use]
    pub fn time_zone(&self) -> Option<&str> {
        self.fields().object("timeZoneUnitDTO")?.text("timeZone")
    }

    /// How long it lasted, in seconds (timer time).
    #[must_use]
    pub fn duration_seconds(&self) -> Option<f64> {
        self.summary()?.float("duration")
    }

    /// Distance, in metres.
    #[must_use]
    pub fn distance_meters(&self) -> Option<f64> {
        self.summary()?.float("distance")
    }

    /// Average heart rate.
    #[must_use]
    pub fn average_heart_rate(&self) -> Option<f64> {
        self.summary()?.float("averageHR")
    }

    /// Calories, in kilocalories.
    #[must_use]
    pub fn calories(&self) -> Option<f64> {
        self.summary()?.float("calories")
    }

    /// The device that recorded it.
    #[must_use]
    pub fn device_id(&self) -> Option<DeviceId> {
        self.fields()
            .object("metadataDTO")?
            .object("deviceMetaDataDTO")?
            .parse("deviceId")
    }
}

/// How many samples to ask for in [`Client::activity_details`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DetailsOptions {
    /// Samples per metric; Garmin thins the recording to this many. The
    /// web app asks for 2,000; ask for more for every recorded second.
    pub max_samples: u32,
    /// Points in the GPS track; 0 for none.
    pub max_polyline: u32,
}

impl Default for DetailsOptions {
    fn default() -> Self {
        Self {
            max_samples: 2_000,
            max_polyline: 4_000,
        }
    }
}

impl DetailsOptions {
    /// `max_samples` samples per metric and no GPS track.
    #[must_use]
    pub fn samples_only(max_samples: u32) -> Self {
        Self {
            max_samples,
            max_polyline: 0,
        }
    }
}

record!(
    /// An activity's recorded samples: one list of values per sample, the
    /// metric descriptors naming each position, and the GPS track.
    ActivityDetails,
    id: ActivityId = "activityId"
);

impl ActivityDetails {
    /// The metrics recorded, by Garmin's key (e.g. `"directHeartRate"`,
    /// `"directSpeed"`, `"directTimestamp"`), in column order.
    #[must_use]
    pub fn metric_keys(&self) -> Vec<&str> {
        let mut keyed: Vec<(i64, &str)> = self
            .fields()
            .objects("metricDescriptors")
            .filter_map(|d| Some((d.int("metricsIndex")?, d.text("key")?)))
            .collect();
        keyed.sort_unstable_by_key(|(index, _)| *index);
        keyed.into_iter().map(|(_, key)| key).collect()
    }

    /// How many samples there are.
    #[must_use]
    pub fn sample_count(&self) -> usize {
        self.fields().objects("activityDetailMetrics").count()
    }

    /// One metric's values, one per sample, by key; `None` if the
    /// activity did not record it. A sample without the value is `None`.
    #[must_use]
    pub fn series(&self, key: &str) -> Option<Vec<Option<f64>>> {
        let index = self
            .fields()
            .objects("metricDescriptors")
            .find(|d| d.text("key") == Some(key))?
            .int("metricsIndex")?;
        let index = usize::try_from(index).ok()?;
        Some(
            self.fields()
                .objects("activityDetailMetrics")
                .map(|sample| {
                    sample
                        .get("metrics")
                        .and_then(serde_json::Value::as_array)
                        .and_then(|values| values.get(index))
                        .and_then(serde_json::Value::as_f64)
                })
                .collect(),
        )
    }
}

record!(
    /// An activity's laps and its events (start, pause, stop).
    ActivitySplits,
    id: ActivityId = "activityId"
);

impl ActivitySplits {
    /// The laps, in order.
    pub fn laps(&self) -> impl Iterator<Item = Fields<'_>> {
        self.fields().objects("lapDTOs")
    }
}

record!(
    /// A strength activity's sets: active sets and rests, each with its
    /// exercise, repetitions and weight.
    ExerciseSets,
    id: ActivityId = "activityId"
);

impl ExerciseSets {
    /// The sets, active and rest, in order.
    pub fn sets(&self) -> impl Iterator<Item = ExerciseSet<'_>> {
        self.fields().objects("exerciseSets").map(ExerciseSet)
    }
}

/// One set, borrowed from [`ExerciseSets`].
#[derive(Debug, Clone, Copy)]
pub struct ExerciseSet<'a>(Fields<'a>);

impl<'a> ExerciseSet<'a> {
    /// Every field.
    #[must_use]
    pub fn fields(self) -> Fields<'a> {
        self.0
    }

    /// `"ACTIVE"` or `"REST"`.
    #[must_use]
    pub fn set_type(self) -> Option<&'a str> {
        self.0.text("setType")
    }

    /// Whether it is a rest between sets.
    #[must_use]
    pub fn is_rest(self) -> bool {
        self.set_type() == Some("REST")
    }

    /// The exercise's category and name, as the exercise catalog names
    /// them (e.g. `("BENCH_PRESS", "BARBELL_BENCH_PRESS")`); Garmin's first
    /// guess when it detected the exercise itself.
    #[must_use]
    pub fn exercise(self) -> Option<(&'a str, Option<&'a str>)> {
        let first = self.0.objects("exercises").next()?;
        Some((first.text("category")?, first.text("name")))
    }

    /// Repetitions.
    #[must_use]
    pub fn repetitions(self) -> Option<i64> {
        self.0.int("repetitionCount")
    }

    /// Weight, as Garmin stores it (grams, as for weigh-ins).
    #[must_use]
    pub fn weight(self) -> Option<f64> {
        self.0.float("weight")
    }

    /// Duration, in seconds.
    #[must_use]
    pub fn duration_seconds(self) -> Option<f64> {
        self.0.float("duration")
    }

    /// When the set started.
    #[must_use]
    pub fn start(self) -> Option<Timestamp> {
        self.0.gmt("startTime")
    }
}

/// What a set is, for comparing what was written with what was read back:
/// type, exercise, repetitions, and weight to the gram.
#[derive(PartialEq)]
struct SetKey {
    set_type: Option<String>,
    exercise: Option<(String, Option<String>)>,
    repetitions: Option<i64>,
    grams: Option<i64>,
}

impl fmt::Display for SetKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.set_type.as_deref().unwrap_or("?"))?;
        if let Some((category, name)) = &self.exercise {
            write!(f, " {category}/{}", name.as_deref().unwrap_or("-"))?;
        }
        if let Some(reps) = self.repetitions {
            write!(f, " x{reps}")?;
        }
        if let Some(grams) = self.grams {
            write!(f, " @{grams}g")?;
        }
        Ok(())
    }
}

fn set_keys(sets: &ExerciseSets) -> Vec<SetKey> {
    sets.sets()
        .map(|set| SetKey {
            set_type: set.set_type().map(str::to_owned),
            exercise: set
                .exercise()
                .map(|(c, n)| (c.to_owned(), n.map(str::to_owned))),
            repetitions: set.repetitions(),
            #[allow(clippy::cast_possible_truncation, reason = "grams fit in i64")]
            grams: set.weight().map(|w| w.round() as i64),
        })
        .collect()
}

impl Client {
    /// **Writes:** replaces every set of the activity `sets.id()` names
    /// with `sets`, then reads them back to confirm.
    ///
    /// Build `sets` from JSON with `serde_json::from_value`, in the shape
    /// [`Client::exercise_sets`] returns (`activityId`, `exerciseSets`).
    /// The result's `undo` puts the previous sets back.
    ///
    /// # Errors
    ///
    /// - [`Error::NotReflected`] if the sets read back differ in type,
    ///   exercise, repetitions or weight; its `undo` restores the previous
    ///   sets.
    /// - [`Error::RateLimited`]: never retried; read the sets to see
    ///   whether it landed.
    /// - Otherwise as [`Client::exercise_sets`].
    pub async fn set_exercise_sets(
        &self,
        sets: &ExerciseSets,
    ) -> Result<Written<ExerciseSets>, Error> {
        let id = sets.id();
        let before = self.exercise_sets(id).await?;
        let path_id = id.to_string();
        let url = self.api_path(
            &["activity-service", "activity", &path_id, "exerciseSets"],
            &[],
        );
        self.write(Method::PUT, &url, Some(sets)).await?;
        let after = self.exercise_sets(id).await?;
        let undo = Undo::SetExerciseSets {
            sets: before.clone(),
        };
        if let Some((expected, found)) = first_difference(&set_keys(sets), &set_keys(&after)) {
            return Err(not_reflected(expected, found, Some(undo)));
        }
        Ok(Written {
            before: Some(before),
            after: Some(after),
            verified: true,
            undo: Some(undo),
        })
    }

    /// One page of activities, newest first.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`]; [`Error::Decode`] if an activity has no
    /// valid id.
    pub async fn activities(&self, query: &ActivityQuery) -> Result<Vec<ActivitySummary>, Error> {
        let (start, limit) = (query.start.to_string(), query.limit.to_string());
        let range = query
            .range
            .map(|r| (r.start().to_string(), r.end().to_string()));
        let mut params: Vec<(&str, &str)> = vec![("start", &start), ("limit", &limit)];
        if let Some((from, to)) = &range {
            params.push(("startDate", from));
            params.push(("endDate", to));
        }
        if let Some(kind) = &query.activity_type {
            params.push(("activityType", kind));
        }
        let url = self.api_path(
            &["activitylist-service", "activities", "search", "activities"],
            &params,
        );
        self.get_list(&url).await
    }

    /// Every activity started within `range`, newest first, reading page
    /// after page until one comes back empty (at most 10,000 activities).
    ///
    /// # Errors
    ///
    /// As [`Client::activities`]; [`Error::InvalidRequest`] if there are
    /// more than 10,000 (narrow the range).
    pub async fn activities_between(
        &self,
        range: DateRange,
    ) -> Result<Vec<ActivitySummary>, Error> {
        let mut all = Vec::new();
        for page in 0..MAX_PAGES {
            let query = ActivityQuery::latest(PAGE_SIZE)
                .within(range)
                .skip(page * PAGE_SIZE);
            let batch = self.activities(&query).await?;
            let last = batch.len() < PAGE_SIZE as usize;
            all.extend(batch);
            if last {
                return Ok(all);
            }
        }
        Err(Error::InvalidRequest {
            reason: "more than 10,000 activities in the range; narrow it",
        })
    }

    /// One activity.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if there is no such activity on this account;
    /// otherwise as [`Client::get_json`].
    pub async fn activity(&self, id: ActivityId) -> Result<Activity, Error> {
        let id = id.to_string();
        let url = self.api_path(&["activity-service", "activity", &id], &[]);
        self.get_typed(&url).await?.ok_or(Error::NotFound)
    }

    /// An activity's samples.
    ///
    /// # Errors
    ///
    /// As [`Client::activity`].
    pub async fn activity_details(
        &self,
        id: ActivityId,
        options: DetailsOptions,
    ) -> Result<ActivityDetails, Error> {
        let id = id.to_string();
        let (samples, polyline) = (
            options.max_samples.to_string(),
            options.max_polyline.to_string(),
        );
        let url = self.api_path(
            &["activity-service", "activity", &id, "details"],
            &[("maxChartSize", &samples), ("maxPolylineSize", &polyline)],
        );
        self.get_typed(&url).await?.ok_or(Error::NotFound)
    }

    /// An activity's laps.
    ///
    /// # Errors
    ///
    /// As [`Client::activity`].
    pub async fn activity_splits(&self, id: ActivityId) -> Result<ActivitySplits, Error> {
        let id = id.to_string();
        let url = self.api_path(&["activity-service", "activity", &id, "splits"], &[]);
        self.get_typed(&url).await?.ok_or(Error::NotFound)
    }

    /// A strength activity's sets.
    ///
    /// # Errors
    ///
    /// As [`Client::activity`].
    pub async fn exercise_sets(&self, id: ActivityId) -> Result<ExerciseSets, Error> {
        let id = id.to_string();
        let url = self.api_path(&["activity-service", "activity", &id, "exerciseSets"], &[]);
        self.get_typed(&url).await?.ok_or(Error::NotFound)
    }

    /// The FIT file the device recorded for the activity, unzipped from
    /// [`Client::original_zip`] (feature `fit-unzip`).
    ///
    /// # Errors
    ///
    /// [`Error::Archive`] if the download is not a zip of one file, or its
    /// checksum fails; otherwise as [`Client::original_zip`].
    #[cfg(feature = "fit-unzip")]
    pub async fn original_file(&self, id: ActivityId) -> Result<Vec<u8>, Error> {
        crate::archive::single_file(&self.original_zip(id).await?)
    }

    /// The activity's original upload as Garmin serves it: a zip archive
    /// holding the FIT file the device recorded. With the `fit-unzip`
    /// feature, [`Client::original_file`] returns the FIT file itself.
    ///
    /// # Errors
    ///
    /// As [`Client::activity`].
    pub async fn original_zip(&self, id: ActivityId) -> Result<Vec<u8>, Error> {
        let id = id.to_string();
        let url = self.api_path(&["download-service", "files", "activity", &id], &[]);
        self.get_bytes(&url).await
    }
}
