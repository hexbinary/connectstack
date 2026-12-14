//! What a write changed, and how to undo it (ADR-0002 §6).
//!
//! Every write reads the state before it, writes, reads the result back,
//! and compares. Garmin's success answer is not evidence: a write whose
//! read-back differs from what was sent is [`Error::NotReflected`]. A
//! write is never repeated after a 429 or a timeout.

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::activities::ExerciseSets;
use crate::client::Client;
use crate::ids::{ScheduleId, WorkoutId};
use crate::training::HrZones;
use crate::workouts::Workout;

/// The outcome of a write: the state before and after, whether reading
/// back confirmed it, and the write that reverses it.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Written<T> {
    /// What was there before; `None` for something new.
    pub before: Option<T>,
    /// What is there now, as read back; `None` once deleted.
    pub after: Option<T>,
    /// Whether reading back confirmed the write. Only a write Garmin
    /// offers no read for is `false`, and says so in its docs.
    pub verified: bool,
    /// The write that puts things back; `None` if there is none.
    pub undo: Option<Undo>,
}

/// A write that reverses another. Perform it with [`Client::undo`]. It
/// serializes to JSON and back, so it can be saved and performed later.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Undo {
    /// Put an activity's exercise sets back as they were.
    SetExerciseSets {
        /// The sets as they were.
        sets: ExerciseSets,
    },
    /// Put the heart-rate zones back as they were.
    SetHrZones {
        /// The zones as they were.
        zones: Vec<HrZones>,
    },
    /// Delete a workout that was created.
    DeleteWorkout {
        /// The new workout.
        id: WorkoutId,
    },
    /// Create again a workout that was deleted. It gets a new id.
    CreateWorkout {
        /// The workout as it was.
        workout: Workout,
    },
    /// Take a scheduled workout off the calendar.
    Unschedule {
        /// The calendar entry.
        id: ScheduleId,
    },
    /// Put a workout back on the calendar. The entry gets a new id.
    Schedule {
        /// The workout.
        workout: WorkoutId,
        /// The day.
        date: Date,
    },
}

impl Client {
    /// Performs `undo`.
    ///
    /// # Errors
    ///
    /// As the write it performs.
    pub async fn undo(&self, undo: &Undo) -> Result<(), Error> {
        match undo {
            Undo::SetExerciseSets { sets } => self.set_exercise_sets(sets).await.map(drop),
            Undo::SetHrZones { zones } => self.set_hr_zones(zones).await.map(drop),
            Undo::DeleteWorkout { id } => self.delete_workout(*id).await.map(drop),
            Undo::CreateWorkout { workout } => {
                let mut map = workout.clone().into_object().into_map();
                map.remove("workoutId");
                self.create_workout(&serde_json::Value::Object(map))
                    .await
                    .map(drop)
            }
            Undo::Unschedule { id } => self.unschedule_workout(*id).await.map(drop),
            Undo::Schedule { workout, date } => {
                self.schedule_workout(*workout, *date).await.map(drop)
            }
        }
    }
}

/// [`Error::NotReflected`] with the two summaries and the write that puts
/// things back.
pub(crate) fn not_reflected(
    expected: impl Into<String>,
    found: impl Into<String>,
    undo: Option<Undo>,
) -> Error {
    Error::NotReflected {
        expected: expected.into(),
        found: found.into(),
        undo: undo.map(Box::new),
    }
}

/// The first position where two summaries differ, as
/// (expected, found), or `None` if they are the same.
pub(crate) fn first_difference<T: PartialEq + std::fmt::Display>(
    expected: &[T],
    found: &[T],
) -> Option<(String, String)> {
    let show = |list: &[T], i: usize| {
        list.get(i).map_or_else(
            || format!("#{} absent", i + 1),
            |x| format!("#{} {x}", i + 1),
        )
    };
    if expected.len() != found.len() {
        return Some((
            format!("{} items", expected.len()),
            format!("{} items", found.len()),
        ));
    }
    let i = expected.iter().zip(found).position(|(a, b)| a != b)?;
    Some((show(expected, i), show(found, i)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differences_name_the_first_item_that_differs() {
        assert_eq!(first_difference(&[1, 2, 3], &[1, 2, 3]), None);
        assert_eq!(
            first_difference(&[1, 2, 3], &[1, 5, 3]),
            Some(("#2 2".to_owned(), "#2 5".to_owned()))
        );
        assert_eq!(
            first_difference(&[1, 2], &[1]),
            Some(("2 items".to_owned(), "1 items".to_owned()))
        );
    }
}
