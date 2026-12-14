//! Every write, against a mock Garmin: the request sent, the read-back
//! that confirms it, the undo it returns, and the failures: a read-back
//! that differs (with the undo inside the error), and a 429 that is never
//! repeated (ADR-0002 §6).

mod common;

use common::*;
use connectstack::activities::ExerciseSets;
use connectstack::ids::{ScheduleId, WorkoutId};
use connectstack::training::HrZones;
use connectstack::{Error, Undo};
use serde_json::{Value, json};
use wiremock::matchers::{body_json, body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SETS: &str = "/activity-service/activity/6000000001/exerciseSets";
const ZONES: &str = "/biometric-service/heartRateZones";

/// GET `p` answers `body`, `times` times, before any later mock for it.
async fn read_once(server: &MockServer, p: &str, body: &Value) {
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .up_to_n_times(1)
        .expect(1)
        .mount(server)
        .await;
}

fn sets_with_reps(reps: i64) -> Value {
    let mut sets = fixture("activities/exercise_sets.json");
    sets["exerciseSets"][0]["repetitionCount"] = json!(reps);
    sets
}

#[tokio::test]
async fn exercise_sets_are_replaced_read_back_and_undoable() {
    let server = MockServer::start().await;
    let before = fixture("activities/exercise_sets.json");
    let wanted = sets_with_reps(12);
    read_once(&server, SETS, &before).await;
    Mock::given(method("PUT"))
        .and(path(SETS))
        .and(body_json(&wanted))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    // Garmin adds fields of its own; only what matters is compared.
    let mut stored = wanted.clone();
    stored["exerciseSets"][0]["probability"] = json!(100.0);
    read_once(&server, SETS, &stored).await;

    let sets: ExerciseSets = serde_json::from_value(wanted).unwrap();
    let written = logged_in(&server).set_exercise_sets(&sets).await.unwrap();
    assert!(written.verified);
    assert_eq!(
        serde_json::to_value(written.before.unwrap()).unwrap(),
        before
    );
    let Some(Undo::SetExerciseSets { sets: undo }) = written.undo else {
        panic!("expected the previous sets as the undo");
    };
    assert_eq!(serde_json::to_value(undo).unwrap(), before);
}

#[tokio::test]
async fn a_write_that_does_not_read_back_is_an_error_carrying_its_undo() {
    let server = MockServer::start().await;
    let before = fixture("activities/exercise_sets.json");
    read_once(&server, SETS, &before).await;
    Mock::given(method("PUT"))
        .and(path(SETS))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    // Garmin said yes, but kept the old sets.
    read_once(&server, SETS, &before).await;

    let sets: ExerciseSets = serde_json::from_value(sets_with_reps(12)).unwrap();
    let err = logged_in(&server)
        .set_exercise_sets(&sets)
        .await
        .unwrap_err();
    let Error::NotReflected {
        expected,
        found,
        undo: Some(undo),
    } = err
    else {
        panic!("expected NotReflected with an undo, got {err:?}");
    };
    assert_eq!(
        expected,
        "#1 ACTIVE BENCH_PRESS/BARBELL_BENCH_PRESS x12 @60000g"
    );
    assert_eq!(
        found,
        "#1 ACTIVE BENCH_PRESS/BARBELL_BENCH_PRESS x8 @60000g"
    );
    assert!(matches!(*undo, Undo::SetExerciseSets { .. }));
}

#[tokio::test]
async fn a_rate_limited_write_is_never_repeated() {
    let server = MockServer::start().await;
    read_once(&server, SETS, &fixture("activities/exercise_sets.json")).await;
    Mock::given(method("PUT"))
        .and(path(SETS))
        .respond_with(ResponseTemplate::new(429).append_header("retry-after", "1"))
        .expect(1)
        .mount(&server)
        .await;
    let sets: ExerciseSets = serde_json::from_value(sets_with_reps(12)).unwrap();
    let err = logged_in(&server)
        .set_exercise_sets(&sets)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::RateLimited { .. }), "{err:?}");
}

#[tokio::test]
async fn hr_zones_are_replaced_whole_and_compared_by_sport() {
    let server = MockServer::start().await;
    let before = fixture("training/hr_zones.json");
    let mut wanted = before.clone();
    wanted[0]["zone5Floor"] = json!(175);
    read_once(&server, ZONES, &before).await;
    Mock::given(method("PUT"))
        .and(path(ZONES))
        .and(body_json(&wanted))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    // Read back in another order: matched by sport, not position.
    let reordered = json!([wanted[1], wanted[0]]);
    read_once(&server, ZONES, &reordered).await;

    let zones: Vec<HrZones> = serde_json::from_value(wanted).unwrap();
    let written = logged_in(&server).set_hr_zones(&zones).await.unwrap();
    assert!(written.verified);
    assert!(matches!(written.undo, Some(Undo::SetHrZones { ref zones }) if zones.len() == 2));

    let err = logged_in(&server).set_hr_zones(&[]).await.unwrap_err();
    assert!(matches!(err, Error::InvalidRequest { .. }), "{err:?}");
}

fn new_workout() -> Value {
    let mut workout = fixture("workouts/workout.json");
    workout.as_object_mut().unwrap().remove("workoutId");
    workout
}

#[tokio::test]
async fn a_workout_is_created_read_back_and_undone_by_deleting_it() {
    let server = MockServer::start().await;
    let stored = fixture("workouts/workout.json");
    Mock::given(method("POST"))
        .and(path("/workout-service/workout"))
        .and(body_partial_json(
            json!({"workoutName": "Synthetic Intervals"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(&stored))
        .expect(1)
        .mount(&server)
        .await;
    // Read back after creating, then by the undo's delete before deleting.
    for _ in 0..2 {
        read_once(&server, "/workout-service/workout/8000000001", &stored).await;
    }
    Mock::given(method("DELETE"))
        .and(path("/workout-service/workout/8000000001"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/workout-service/workout/8000000001"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let client = logged_in(&server);
    let created = client.create_workout(&new_workout()).await.unwrap();
    assert!(created.verified && created.before.is_none());
    let undo = created.undo.unwrap();
    assert!(matches!(undo, Undo::DeleteWorkout { id } if id.get() == 8_000_000_001));
    client.undo(&undo).await.unwrap();
}

#[tokio::test]
async fn a_workout_with_an_id_or_not_an_object_is_refused_unsent() {
    let server = MockServer::start().await;
    let client = logged_in(&server);
    for bad in [fixture("workouts/workout.json"), json!([1, 2])] {
        let err = client.create_workout(&bad).await.unwrap_err();
        assert!(matches!(err, Error::InvalidRequest { .. }), "{err:?}");
    }
}

#[tokio::test]
async fn a_created_workout_that_reads_back_different_is_undone_by_the_error() {
    let server = MockServer::start().await;
    let mut stored = fixture("workouts/workout.json");
    Mock::given(method("POST"))
        .and(path("/workout-service/workout"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&stored))
        .mount(&server)
        .await;
    stored["workoutSegments"][0]["workoutSteps"] = json!([]);
    read_once(&server, "/workout-service/workout/8000000001", &stored).await;
    let err = logged_in(&server)
        .create_workout(&new_workout())
        .await
        .unwrap_err();
    let Error::NotReflected { found, undo, .. } = err else {
        panic!("expected NotReflected, got {err:?}");
    };
    assert_eq!(found, "Synthetic Intervals (running, 0 steps)");
    assert!(matches!(undo.as_deref(), Some(Undo::DeleteWorkout { .. })));
}

#[tokio::test]
async fn a_deleted_workout_that_is_still_there_is_not_reflected() {
    let server = MockServer::start().await;
    let stored = fixture("workouts/workout.json");
    Mock::given(method("GET"))
        .and(path("/workout-service/workout/8000000001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&stored))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/workout-service/workout/8000000001"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let err = logged_in(&server)
        .delete_workout(WorkoutId::new(8_000_000_001).unwrap())
        .await
        .unwrap_err();
    let Error::NotReflected { undo, .. } = err else {
        panic!("expected NotReflected, got {err:?}");
    };
    // The undo recreates the workout as it was.
    assert!(matches!(undo.as_deref(), Some(Undo::CreateWorkout { .. })));
}

fn schedule_entry() -> Value {
    json!({
        "workoutScheduleId": 9_000_000_001_u64,
        "calendarDate": "2026-03-01",
        "workout": {"workoutId": 8_000_000_001_u64, "workoutName": "Synthetic Intervals"},
        "ownerId": 7_000_000_001_u64,
    })
}

#[tokio::test]
async fn scheduling_reads_the_entry_back_and_unscheduling_confirms_it_is_gone() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/workout-service/schedule/8000000001"))
        .and(body_json(json!({"date": "2026-03-01"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(schedule_entry()))
        .expect(1)
        .mount(&server)
        .await;
    for _ in 0..2 {
        read_once(
            &server,
            "/workout-service/schedule/9000000001",
            &schedule_entry(),
        )
        .await;
    }
    Mock::given(method("DELETE"))
        .and(path("/workout-service/schedule/9000000001"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/workout-service/schedule/9000000001"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let client = logged_in(&server);
    let workout = WorkoutId::new(8_000_000_001).unwrap();
    let day = "2026-03-01".parse().unwrap();
    let scheduled = client.schedule_workout(workout, day).await.unwrap();
    let entry = scheduled.after.unwrap();
    assert_eq!(entry.id().get(), 9_000_000_001);
    assert_eq!(
        (entry.workout_id(), entry.date()),
        (Some(workout), Some(day))
    );
    assert!(matches!(scheduled.undo, Some(Undo::Unschedule { id }) if id == entry.id()));

    let removed = client
        .unschedule_workout(ScheduleId::new(9_000_000_001).unwrap())
        .await
        .unwrap();
    assert!(removed.verified && removed.after.is_none());
    assert!(matches!(
        removed.undo,
        Some(Undo::Schedule { workout: w, date }) if w == workout && date == day
    ));
}

#[tokio::test]
async fn sending_to_the_last_used_device_is_reported_unverified() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/device-service/deviceservice/mylastused"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("devices/last_used.json")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/workout-service/workout/8000000001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("workouts/workout.json")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/device-service/devicemessage/messages"))
        .and(body_partial_json(json!([{
            "deviceId": 3_000_000_001_u64,
            "messageUrl": "workout-service/workout/FIT/8000000001",
            "messageType": "workouts",
            "messageName": "Synthetic Intervals",
            "fileType": "FIT",
            "metaDataId": 8_000_000_001_u64,
        }])))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"messageId": 1}])))
        .expect(1)
        .mount(&server)
        .await;
    let sent = logged_in(&server)
        .send_workout_to_device(WorkoutId::new(8_000_000_001).unwrap(), None)
        .await
        .unwrap();
    assert!(!sent.verified);
    assert!(sent.undo.is_none());
    assert!(sent.after.is_some());
}
