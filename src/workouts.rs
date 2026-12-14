//! Workouts: the account's workout library; creating, deleting,
//! scheduling and sending workouts to a device.

use jiff::civil::{Date, DateTime};
use reqwest::Method;
use serde_json::{Value, json};

use crate::Error;
use crate::client::Client;
use crate::ids::{DeviceId, ScheduleId, WorkoutId};
use crate::object::{Fields, record};
use crate::write::{Undo, Written, not_reflected};

record!(
    /// A workout as the workout list shows it: name, sport, estimate.
    WorkoutSummary,
    id: WorkoutId = "workoutId"
);

impl WorkoutSummary {
    /// Its name.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.fields().text("workoutName")
    }

    /// Garmin's sport key, e.g. `"running"` or `"strength_training"`.
    #[must_use]
    pub fn sport(&self) -> Option<&str> {
        self.fields().object("sportType")?.text("sportTypeKey")
    }

    /// When it was last changed (local time).
    #[must_use]
    pub fn updated(&self) -> Option<DateTime> {
        self.fields().local("updateDate")
    }

    /// Garmin's estimate of how long it takes, in seconds.
    #[must_use]
    pub fn estimated_seconds(&self) -> Option<i64> {
        self.fields().int("estimatedDurationInSecs")
    }
}

record!(
    /// One workout in full: its segments and steps.
    Workout,
    id: WorkoutId = "workoutId"
);

impl Workout {
    /// Its name.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.fields().text("workoutName")
    }

    /// Garmin's sport key, e.g. `"running"`.
    #[must_use]
    pub fn sport(&self) -> Option<&str> {
        self.fields().object("sportType")?.text("sportTypeKey")
    }

    /// Its description.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.fields().text("description")
    }

    /// The segments (one, except in multisport workouts).
    pub fn segments(&self) -> impl Iterator<Item = Fields<'_>> {
        self.fields().objects("workoutSegments")
    }

    /// Every top-level step of every segment, in order. A repeat block is
    /// one step whose own steps are under `workoutSteps`.
    pub fn steps(&self) -> impl Iterator<Item = Fields<'_>> {
        self.segments().flat_map(|s| s.objects("workoutSteps"))
    }
}

/// Every step of `workout`, nested repeat steps included.
fn step_count(workout: &Workout) -> usize {
    fn count<'a>(steps: impl Iterator<Item = Fields<'a>>) -> usize {
        steps
            .map(|step| 1 + count(step.objects("workoutSteps")))
            .sum()
    }
    count(workout.steps())
}

/// What a workout is, for comparing what was sent with what was read back.
fn workout_summary(name: Option<&str>, sport: Option<&str>, steps: usize) -> String {
    format!(
        "{} ({}, {steps} steps)",
        name.unwrap_or("?"),
        sport.unwrap_or("?")
    )
}

record!(
    /// A workout placed on the calendar.
    ScheduledWorkout,
    id: ScheduleId = "workoutScheduleId"
);

impl ScheduledWorkout {
    /// The day it is scheduled for.
    #[must_use]
    pub fn date(&self) -> Option<Date> {
        self.fields().date("calendarDate")
    }

    /// The workout scheduled.
    #[must_use]
    pub fn workout_id(&self) -> Option<WorkoutId> {
        self.fields()
            .object("workout")
            .and_then(|w| w.parse("workoutId"))
            .or_else(|| self.fields().parse("workoutId"))
    }
}

record!(
    /// Garmin's answer to sending a workout to a device.
    DeviceMessage
);

impl Client {
    /// **Writes:** adds a workout to the library, then reads it back to
    /// confirm. `workout` is Garmin's workout JSON, as
    /// [`Client::workout`] returns it, without `workoutId`. The result's
    /// `undo` deletes it.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidRequest`] if `workout` is not a JSON object, or
    ///   carries a `workoutId` (Garmin assigns one).
    /// - [`Error::NotReflected`] if the workout read back differs in name,
    ///   sport or number of steps; its `undo` deletes it.
    /// - [`Error::Decode`] if Garmin's answer has no `workoutId`.
    /// - Otherwise as [`Client::workout`]; never retried after a 429.
    pub async fn create_workout(&self, workout: &Value) -> Result<Written<Workout>, Error> {
        let Some(map) = workout.as_object() else {
            return Err(Error::InvalidRequest {
                reason: "a workout is a JSON object",
            });
        };
        if map.contains_key("workoutId") {
            return Err(Error::InvalidRequest {
                reason: "a new workout has no workoutId; Garmin assigns one",
            });
        }
        let url = self.api_path(&["workout-service", "workout"], &[]);
        let answer = self.write(Method::POST, &url, Some(workout)).await?;
        let created: Workout = crate::decode::json(&answer)?;
        let after = self.workout(created.id()).await?;
        let undo = Undo::DeleteWorkout { id: after.id() };

        let sent_sport = map
            .get("sportType")
            .and_then(|s| s.get("sportTypeKey"))
            .and_then(Value::as_str);
        let sent_steps: usize = {
            fn count(steps: Option<&Value>) -> usize {
                steps.and_then(Value::as_array).map_or(0, |steps| {
                    steps
                        .iter()
                        .map(|step| 1 + count(step.get("workoutSteps")))
                        .sum()
                })
            }
            map.get("workoutSegments")
                .and_then(Value::as_array)
                .map_or(0, |segments| {
                    segments.iter().map(|s| count(s.get("workoutSteps"))).sum()
                })
        };
        let expected = workout_summary(
            map.get("workoutName").and_then(Value::as_str),
            sent_sport,
            sent_steps,
        );
        let found = workout_summary(after.name(), after.sport(), step_count(&after));
        if expected != found {
            return Err(not_reflected(expected, found, Some(undo)));
        }
        Ok(Written {
            before: None,
            after: Some(after),
            verified: true,
            undo: Some(undo),
        })
    }

    /// **Writes:** deletes a workout from the library, then confirms it is
    /// gone. The result's `before` is the workout as it was, and its
    /// `undo` creates it again (with a new id).
    ///
    /// # Errors
    ///
    /// - [`Error::NotFound`] if there is no such workout.
    /// - [`Error::NotReflected`] if it can still be read afterwards.
    /// - Otherwise as [`Client::workout`]; never retried after a 429.
    pub async fn delete_workout(&self, id: WorkoutId) -> Result<Written<Workout>, Error> {
        let before = self.workout(id).await?;
        let path_id = id.to_string();
        let url = self.api_path(&["workout-service", "workout", &path_id], &[]);
        self.write(Method::DELETE, &url, None::<&()>).await?;
        let undo = Undo::CreateWorkout {
            workout: before.clone(),
        };
        match self.workout(id).await {
            Err(Error::NotFound) => Ok(Written {
                before: Some(before),
                after: None,
                verified: true,
                undo: Some(undo),
            }),
            Ok(_) => Err(not_reflected("deleted", "still there", Some(undo))),
            Err(other) => Err(other),
        }
    }

    /// One calendar entry.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if there is no such entry; otherwise as
    /// [`Client::get_json`].
    pub async fn scheduled_workout(&self, id: ScheduleId) -> Result<ScheduledWorkout, Error> {
        let path_id = id.to_string();
        let url = self.api_path(&["workout-service", "schedule", &path_id], &[]);
        self.get_typed(&url).await?.ok_or(Error::NotFound)
    }

    /// **Writes:** puts a workout on the calendar for `date`, then reads
    /// the entry back to confirm. The result's `undo` takes it off again.
    ///
    /// # Errors
    ///
    /// - [`Error::NotFound`] if there is no such workout.
    /// - [`Error::NotReflected`] if the entry read back has another workout
    ///   or day; its `undo` removes it.
    /// - [`Error::Decode`] if Garmin's answer has no `workoutScheduleId`.
    /// - Otherwise as [`Client::get_json`]; never retried after a 429.
    pub async fn schedule_workout(
        &self,
        workout: WorkoutId,
        date: Date,
    ) -> Result<Written<ScheduledWorkout>, Error> {
        let path_id = workout.to_string();
        let url = self.api_path(&["workout-service", "schedule", &path_id], &[]);
        let body = json!({ "date": date.to_string() });
        let answer = self.write(Method::POST, &url, Some(&body)).await?;
        let created: ScheduledWorkout = crate::decode::json(&answer)?;
        let after = self.scheduled_workout(created.id()).await?;
        let undo = Undo::Unschedule { id: after.id() };
        let found = (after.workout_id(), after.date());
        if found != (Some(workout), Some(date)) {
            return Err(not_reflected(
                format!("workout {workout} on {date}"),
                format!(
                    "workout {} on {}",
                    found.0.map_or_else(|| "?".to_owned(), |w| w.to_string()),
                    found.1.map_or_else(|| "?".to_owned(), |d| d.to_string())
                ),
                Some(undo),
            ));
        }
        Ok(Written {
            before: None,
            after: Some(after),
            verified: true,
            undo: Some(undo),
        })
    }

    /// **Writes:** takes a workout off the calendar (the workout stays in
    /// the library), then confirms the entry is gone. The result's `undo`
    /// schedules it again (as a new entry).
    ///
    /// # Errors
    ///
    /// - [`Error::NotFound`] if there is no such entry.
    /// - [`Error::NotReflected`] if it can still be read afterwards.
    /// - Otherwise as [`Client::get_json`]; never retried after a 429.
    pub async fn unschedule_workout(
        &self,
        id: ScheduleId,
    ) -> Result<Written<ScheduledWorkout>, Error> {
        let before = self.scheduled_workout(id).await?;
        let path_id = id.to_string();
        let url = self.api_path(&["workout-service", "schedule", &path_id], &[]);
        self.write(Method::DELETE, &url, None::<&()>).await?;
        let undo = match (before.workout_id(), before.date()) {
            (Some(workout), Some(date)) => Some(Undo::Schedule { workout, date }),
            _ => None,
        };
        match self.scheduled_workout(id).await {
            Err(Error::NotFound) => Ok(Written {
                before: Some(before),
                after: None,
                verified: true,
                undo,
            }),
            Ok(_) => Err(not_reflected("removed", "still there", undo)),
            Err(other) => Err(other),
        }
    }

    /// **Writes:** queues a workout to be sent to a device at its next
    /// sync, to the device last used when `device` is `None`.
    ///
    /// **Not verified:** Garmin offers no read of a device's queue, so the
    /// result has `verified: false`, its answer in `after`, and no `undo`
    /// (deleting the workout from the library is the nearest thing).
    ///
    /// # Errors
    ///
    /// - [`Error::NotFound`] if there is no such workout.
    /// - [`Error::InvalidRequest`] if `device` is `None` and no device has
    ///   been used.
    /// - Otherwise as [`Client::get_json`]; never retried after a 429.
    pub async fn send_workout_to_device(
        &self,
        workout: WorkoutId,
        device: Option<DeviceId>,
    ) -> Result<Written<DeviceMessage>, Error> {
        let device = match device {
            Some(device) => device,
            None => self
                .device_last_used()
                .await?
                .and_then(|d| d.device_id())
                .ok_or(Error::InvalidRequest {
                    reason: "no device has been used; name one",
                })?,
        };
        let name = self
            .workout(workout)
            .await?
            .name()
            .unwrap_or_default()
            .to_owned();
        let body = json!([{
            "deviceId": device.get(),
            "messageUrl": format!("workout-service/workout/FIT/{workout}"),
            "messageType": "workouts",
            "groupName": null,
            "messageName": name,
            "priority": 1,
            "fileType": "FIT",
            "metaDataId": workout.get(),
        }]);
        let url = self.api_path(&["device-service", "devicemessage", "messages"], &[]);
        let answer = self.write(Method::POST, &url, Some(&body)).await?;
        let after = if crate::decode::is_nothing(&answer) {
            None
        } else {
            // A list of message results, or one; kept as Garmin sent it.
            let value: Value = crate::decode::json(&answer)?;
            let object = match value {
                Value::Object(map) => map,
                other => {
                    let mut map = serde_json::Map::new();
                    map.insert("messages".to_owned(), other);
                    map
                }
            };
            Some(DeviceMessage(object.into()))
        };
        Ok(Written {
            before: None,
            after,
            verified: false,
            undo: None,
        })
    }

    /// A page of the workout library, newest first.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`]; [`Error::Decode`] if a workout has no
    /// valid id.
    pub async fn workouts(&self, start: u32, limit: u32) -> Result<Vec<WorkoutSummary>, Error> {
        let (start, limit) = (start.to_string(), limit.to_string());
        let url = self.api_path(
            &["workout-service", "workouts"],
            &[("start", &start), ("limit", &limit)],
        );
        self.get_list(&url).await
    }

    /// One workout.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if the account has no such workout; otherwise as
    /// [`Client::get_json`].
    pub async fn workout(&self, id: WorkoutId) -> Result<Workout, Error> {
        let id = id.to_string();
        let url = self.api_path(&["workout-service", "workout", &id], &[]);
        self.get_typed(&url).await?.ok_or(Error::NotFound)
    }
}
