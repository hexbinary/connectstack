//! Workouts: the account's workout library; creating, deleting,
//! scheduling and sending workouts to a device.

use jiff::civil::DateTime;

use crate::Error;
use crate::client::Client;
use crate::ids::WorkoutId;
use crate::object::{Fields, record};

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

impl Client {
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
