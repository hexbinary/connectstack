//! Every read, against a mock Garmin with synthetic fixtures: the request
//! (path, parameters, the display name only where Garmin wants it), the
//! typed accessors, and that the answer serializes back unchanged
//! (ADR-0003).

mod common;

use common::*;
use connectstack::activities::{ActivityQuery, DetailsOptions};
use connectstack::ids::{ActivityId, DeviceId, WorkoutId};
use connectstack::{Client, Date, DateRange, Error};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockBuilder, MockServer, ResponseTemplate};

const DAY: &str = "2026-01-15";
const NAME: &str = "synthetic-display-name";

fn day() -> Date {
    DAY.parse().unwrap()
}

/// A mock answering `request` with a fixture, called exactly once.
async fn answer(server: &MockServer, request: MockBuilder, fixture_path: &str) -> Value {
    let body = fixture(fixture_path);
    request
        .respond_with(ResponseTemplate::new(200).set_body_json(&body))
        .expect(1)
        .mount(server)
        .await;
    body
}

fn get(p: &str) -> MockBuilder {
    Mock::given(method("GET")).and(path(p))
}

/// A client whose display name the mock serves, for the wellness calls
/// that put it in the path.
async fn with_profile(server: &MockServer) -> Client {
    Mock::given(method("GET"))
        .and(path("/userprofile-service/socialProfile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"displayName": NAME})))
        // Once per client, however many calls need it.
        .expect(1)
        .mount(server)
        .await;
    logged_in(server)
}

fn round_trips<T: serde::Serialize>(value: &T, original: &Value) {
    assert_eq!(&serde_json::to_value(value).unwrap(), original);
}

#[tokio::test]
async fn devices() {
    let server = MockServer::start().await;
    let list = answer(
        &server,
        get("/device-service/deviceregistration/devices"),
        "devices/devices.json",
    )
    .await;
    let last_used = answer(
        &server,
        get("/device-service/deviceservice/mylastused"),
        "devices/last_used.json",
    )
    .await;
    let settings = answer(
        &server,
        get("/device-service/deviceservice/device-info/settings/3000000001"),
        "devices/settings.json",
    )
    .await;
    let client = logged_in(&server);

    let devices = client.devices().await.unwrap();
    assert_eq!(devices.len(), 2);
    let watch = &devices[0];
    assert_eq!(watch.id().get(), 3_000_000_001);
    // An id sent as a string of digits is read too.
    assert_eq!(devices[1].id().get(), 3_000_000_002);
    assert_eq!(watch.display_name(), Some("Synthetic Watch"));
    assert_eq!(watch.product_name(), Some("Synthetic Model 1"));
    assert_eq!(watch.status(), Some("active"));
    assert_eq!(watch.firmware(), Some("1.23"));
    assert_eq!(watch.is_primary(), Some(true));
    assert_eq!(watch.registered().unwrap().as_second(), 1_768_464_000);
    assert_eq!(devices[1].firmware(), None);
    round_trips(&devices, &list);

    let used = client.device_last_used().await.unwrap().unwrap();
    assert_eq!(used.device_id(), Some(watch.id()));
    assert_eq!(used.name(), Some("Synthetic Watch"));
    round_trips(&used, &last_used);

    let found = client.device_settings(watch.id()).await.unwrap();
    round_trips(&found, &settings);
}

#[tokio::test]
async fn daily_summary_sleep_and_heart_rate_use_the_display_name_fetched_once() {
    let server = MockServer::start().await;
    let summary = answer(
        &server,
        get(&format!("/usersummary-service/usersummary/daily/{NAME}"))
            .and(query_param("calendarDate", DAY)),
        "wellness/daily_summary.json",
    )
    .await;
    let sleep = answer(
        &server,
        get(&format!("/wellness-service/wellness/dailySleepData/{NAME}"))
            .and(query_param("date", DAY))
            .and(query_param("nonSleepBufferMinutes", "60")),
        "wellness/sleep.json",
    )
    .await;
    let hr = answer(
        &server,
        get(&format!("/wellness-service/wellness/dailyHeartRate/{NAME}"))
            .and(query_param("date", DAY)),
        "wellness/heart_rates.json",
    )
    .await;
    let client = with_profile(&server).await;

    let d = client.daily_summary(day()).await.unwrap().unwrap();
    assert_eq!(d.date(), Some(day()));
    assert_eq!(d.steps(), Some(8421));
    // Sent as an integer, read as a float.
    assert_eq!(d.distance_meters(), Some(6310.0));
    assert_eq!(d.resting_heart_rate(), Some(52));
    assert_eq!(d.heart_rate_range(), (Some(47), Some(151)));
    assert_eq!(d.average_stress(), Some(31));
    assert_eq!(d.body_battery_range(), (Some(12), Some(88)));
    assert_eq!(d.total_kilocalories(), Some(2410.0));
    assert_eq!(d.intensity_minutes(), (Some(20), Some(15)));
    assert_eq!(d.sleeping_seconds(), Some(27000));
    // `2410.0` and `3.0` stay floats when written back.
    round_trips(&d, &summary);

    let s = client.sleep(day()).await.unwrap().unwrap();
    assert_eq!(s.date(), Some(day()));
    assert_eq!(s.end().unwrap().as_second(), 1_768_464_000);
    assert_eq!(s.start().unwrap().as_second(), 1_768_464_000 - 28_800);
    assert_eq!(s.sleep_seconds(), Some(27000));
    let stages = s.stage_seconds();
    assert_eq!(
        (stages.deep, stages.light, stages.rem, stages.awake),
        (Some(5400), Some(14400), Some(7200), Some(600))
    );
    assert_eq!(s.score(), Some(81));
    assert_eq!(s.resting_heart_rate(), Some(49));
    assert_eq!(s.average_overnight_hrv(), Some(48.0));
    round_trips(&s, &sleep);

    let h = client.heart_rates(day()).await.unwrap().unwrap();
    assert_eq!(h.resting(), Some(52));
    assert_eq!(h.resting_seven_day_average(), Some(53));
    assert_eq!(h.range(), (Some(47), Some(151)));
    let values: Vec<Option<f64>> = h.samples().iter().map(|x| x.value).collect();
    assert_eq!(values, [Some(60.0), None, Some(63.0)]);
    round_trips(&h, &hr);
}

#[tokio::test]
async fn hrv_body_battery_stress_and_weigh_ins() {
    let server = MockServer::start().await;
    let hrv = answer(
        &server,
        get(&format!("/hrv-service/hrv/{DAY}")),
        "wellness/hrv.json",
    )
    .await;
    let bb = answer(
        &server,
        get("/wellness-service/wellness/bodyBattery/reports/daily")
            .and(query_param("startDate", DAY))
            .and(query_param("endDate", DAY)),
        "wellness/body_battery.json",
    )
    .await;
    let stress = answer(
        &server,
        get(&format!("/wellness-service/wellness/dailyStress/{DAY}")),
        "wellness/stress.json",
    )
    .await;
    let weigh = answer(
        &server,
        get("/weight-service/weight/range/2026-01-01/2026-01-15")
            .and(query_param("includeAll", "true")),
        "wellness/weigh_ins.json",
    )
    .await;
    let client = logged_in(&server);

    let h = client.hrv(day()).await.unwrap().unwrap();
    assert_eq!(h.last_night_average(), Some(48));
    assert_eq!(h.weekly_average(), Some(51));
    assert_eq!(h.status(), Some("BALANCED"));
    assert_eq!(h.reading_count(), 2);
    round_trips(&h, &hrv);

    let days = client.body_battery(DateRange::day(day())).await.unwrap();
    assert_eq!(days.len(), 1);
    assert_eq!(days[0].date(), Some(day()));
    assert_eq!((days[0].charged(), days[0].drained()), (Some(60), Some(55)));
    assert_eq!(days[0].samples().len(), 2);
    round_trips(&days, &bb);

    let s = client.stress(day()).await.unwrap().unwrap();
    assert_eq!((s.average(), s.max()), (Some(31), Some(90)));
    // Garmin's negative codes are no reading.
    let values: Vec<Option<f64>> = s.samples().iter().map(|x| x.value).collect();
    assert_eq!(values, [Some(25.0), None, None, Some(40.0)]);
    round_trips(&s, &stress);

    let range = DateRange::new("2026-01-01".parse().unwrap(), day()).unwrap();
    let w = client.weigh_ins(range).await.unwrap();
    let entries: Vec<_> = w.entries().collect();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].weight_kg(), Some(72.5));
    assert_eq!(entries[0].bmi(), Some(22.4));
    assert_eq!(entries[0].body_fat_percent(), Some(15.5));
    assert_eq!(entries[0].source(), Some("INDEX_SCALE"));
    assert_eq!(entries[2].date(), Some(day()));
    round_trips(&w, &weigh);
}

#[tokio::test]
async fn empty_days_are_none_not_errors() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/hrv-service/hrv/{DAY}")))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/wellness-service/wellness/dailyStress/{DAY}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_string("null"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/weight-service/weight/range/2026-01-15/2026-01-15"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/metrics-service/metrics/trainingreadiness/{DAY}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    let client = logged_in(&server);
    assert!(client.hrv(day()).await.unwrap().is_none());
    assert!(client.stress(day()).await.unwrap().is_none());
    assert_eq!(
        client
            .weigh_ins(DateRange::day(day()))
            .await
            .unwrap()
            .entries()
            .count(),
        0
    );
    assert_eq!(client.training_readiness(day()).await.unwrap().len(), 0);
}

#[tokio::test]
async fn training() {
    let server = MockServer::start().await;
    let readiness = answer(
        &server,
        get(&format!("/metrics-service/metrics/trainingreadiness/{DAY}")),
        "training/readiness.json",
    )
    .await;
    let status = answer(
        &server,
        get(&format!(
            "/metrics-service/metrics/trainingstatus/aggregated/{DAY}"
        )),
        "training/status.json",
    )
    .await;
    let max = answer(
        &server,
        get("/metrics-service/metrics/maxmet/daily/2026-01-14/2026-01-15"),
        "training/max_metrics.json",
    )
    .await;
    let zones = answer(
        &server,
        get("/biometric-service/heartRateZones"),
        "training/hr_zones.json",
    )
    .await;
    let client = logged_in(&server);

    let r = client.training_readiness(day()).await.unwrap();
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].score(), Some(72));
    assert_eq!(r[0].level(), Some("HIGH"));
    assert_eq!(r[0].recovery_minutes(), Some(120));
    assert_eq!(r[0].at().unwrap().as_second(), 1_768_464_000);
    assert_eq!(r[1].recovery_minutes(), None);
    round_trips(&r, &readiness);

    let t = client.training_status(day()).await.unwrap().unwrap();
    assert_eq!(t.latest().count(), 2);
    // The primary device's phrase, though it is listed second.
    assert_eq!(t.status_phrase(), Some("PRODUCTIVE_1"));
    round_trips(&t, &status);

    let range = DateRange::new("2026-01-14".parse().unwrap(), day()).unwrap();
    let m = client.max_metrics(range).await.unwrap();
    assert_eq!(m[0].date(), Some(day()));
    assert_eq!(m[0].vo2_max(), Some(51.3));
    assert_eq!(m[0].cycling_vo2_max(), None);
    // Falls back to the rounded value; the integer reads as a float.
    assert_eq!(m[1].vo2_max(), Some(51.0));
    assert_eq!(m[1].cycling_vo2_max(), Some(48.2));
    round_trips(&m, &max);

    let z = client.hr_zones().await.unwrap();
    assert_eq!(z[0].sport(), Some("DEFAULT"));
    assert_eq!(z[0].method(), Some("HR_RESERVE"));
    assert_eq!(
        z[0].floors(),
        [Some(100), Some(118), Some(136), Some(154), Some(172)]
    );
    assert_eq!(
        (
            z[0].max_heart_rate(),
            z[0].resting_heart_rate(),
            z[0].lactate_threshold()
        ),
        (Some(190), Some(50), Some(165))
    );
    assert_eq!(z[1].floors()[1], None);
    round_trips(&z, &zones);
}

#[tokio::test]
async fn activities() {
    let server = MockServer::start().await;
    let list = answer(
        &server,
        get("/activitylist-service/activities/search/activities")
            .and(query_param("start", "0"))
            .and(query_param("limit", "20"))
            .and(query_param("startDate", "2026-01-01"))
            .and(query_param("endDate", DAY))
            .and(query_param("activityType", "running")),
        "activities/list.json",
    )
    .await;
    let one = answer(
        &server,
        get("/activity-service/activity/6000000002"),
        "activities/activity.json",
    )
    .await;
    let details = answer(
        &server,
        get("/activity-service/activity/6000000002/details")
            .and(query_param("maxChartSize", "500"))
            .and(query_param("maxPolylineSize", "0")),
        "activities/details.json",
    )
    .await;
    let splits = answer(
        &server,
        get("/activity-service/activity/6000000002/splits"),
        "activities/splits.json",
    )
    .await;
    let sets = answer(
        &server,
        get("/activity-service/activity/6000000001/exerciseSets"),
        "activities/exercise_sets.json",
    )
    .await;
    let client = logged_in(&server);

    let range = DateRange::new("2026-01-01".parse().unwrap(), day()).unwrap();
    let query = ActivityQuery::default().within(range).of_type("running");
    let found = client.activities(&query).await.unwrap();
    let run = &found[0];
    assert_eq!(run.id().get(), 6_000_000_002);
    assert_eq!(run.name(), Some("Synthetic Run"));
    assert_eq!(run.type_key(), Some("running"));
    // A space-separated GMT time, as the list writes it.
    assert_eq!(run.start().unwrap().as_second(), 1_768_464_000);
    assert_eq!(
        run.start_local().unwrap().to_string(),
        "2026-01-15T03:00:00"
    );
    assert_eq!(run.duration_seconds(), Some(1800.5));
    assert_eq!(run.distance_meters(), Some(5000.0));
    assert_eq!(run.average_heart_rate(), Some(140.0));
    assert_eq!(run.calories(), Some(350.0));
    assert_eq!(run.device_id().map(DeviceId::get), Some(3_000_000_001));
    round_trips(&found, &list);

    let id = ActivityId::new(6_000_000_002).unwrap();
    let a = client.activity(id).await.unwrap();
    assert_eq!(a.id(), id);
    assert_eq!(a.type_key(), Some("running"));
    assert_eq!(a.start().unwrap().as_second(), 1_768_464_000);
    assert_eq!(a.time_zone(), Some("America/Toronto"));
    assert_eq!(a.duration_seconds(), Some(1800.5));
    assert_eq!(a.device_id().map(DeviceId::get), Some(3_000_000_001));
    round_trips(&a, &one);

    let d = client
        .activity_details(id, DetailsOptions::samples_only(500))
        .await
        .unwrap();
    // In column order, whatever order the descriptors come in.
    assert_eq!(d.metric_keys(), ["directTimestamp", "directHeartRate"]);
    assert_eq!(d.sample_count(), 3);
    assert_eq!(
        d.series("directHeartRate").unwrap(),
        [Some(120.0), None, Some(125.0)]
    );
    assert_eq!(d.series("directPower"), None);
    round_trips(&d, &details);

    let s = client.activity_splits(id).await.unwrap();
    assert_eq!(s.laps().count(), 2);
    round_trips(&s, &splits);

    let strength = client
        .exercise_sets(ActivityId::new(6_000_000_001).unwrap())
        .await
        .unwrap();
    let all: Vec<_> = strength.sets().collect();
    assert_eq!(all.len(), 3);
    assert!(!all[0].is_rest() && all[1].is_rest());
    assert_eq!(
        all[0].exercise(),
        Some(("BENCH_PRESS", Some("BARBELL_BENCH_PRESS")))
    );
    assert_eq!(all[2].exercise(), Some(("SQUAT", None)));
    assert_eq!(all[1].exercise(), None);
    assert_eq!(all[0].repetitions(), Some(8));
    assert_eq!(all[0].weight(), Some(60000.0));
    assert_eq!(all[0].start().unwrap().as_second(), 1_768_464_000);
    round_trips(&strength, &sets);
}

#[tokio::test]
async fn activities_between_reads_pages_until_a_short_one() {
    let server = MockServer::start().await;
    let item = |n: u64| json!({"activityId": 6_000_000_000_u64 + n});
    let full: Vec<Value> = (1..=100).map(item).collect();
    let short: Vec<Value> = (101..=103).map(item).collect();
    for (start, page) in [("0", full), ("100", short)] {
        Mock::given(method("GET"))
            .and(path("/activitylist-service/activities/search/activities"))
            .and(query_param("start", start))
            .and(query_param("limit", "100"))
            .respond_with(ResponseTemplate::new(200).set_body_json(page))
            .expect(1)
            .mount(&server)
            .await;
    }
    let range = DateRange::new("2026-01-01".parse().unwrap(), day()).unwrap();
    let all = logged_in(&server).activities_between(range).await.unwrap();
    assert_eq!(all.len(), 103);
}

#[tokio::test]
async fn an_activity_without_an_id_is_a_decode_error_naming_it() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/activitylist-service/activities/search/activities"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([{"activityId": 1}, {"activityName": "x"}])),
        )
        .mount(&server)
        .await;
    let err = logged_in(&server)
        .activities(&ActivityQuery::latest(2))
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::Decode { ref path } if path == "[1].activityId"),
        "{err:?}"
    );
}

#[tokio::test]
async fn workouts() {
    let server = MockServer::start().await;
    let list = answer(
        &server,
        get("/workout-service/workouts")
            .and(query_param("start", "0"))
            .and(query_param("limit", "10")),
        "workouts/list.json",
    )
    .await;
    let one = answer(
        &server,
        get("/workout-service/workout/8000000001"),
        "workouts/workout.json",
    )
    .await;
    let client = logged_in(&server);

    let found = client.workouts(0, 10).await.unwrap();
    assert_eq!(found[0].id().get(), 8_000_000_001);
    assert_eq!(found[0].name(), Some("Synthetic Intervals"));
    assert_eq!(found[0].sport(), Some("running"));
    assert_eq!(
        found[0].updated().unwrap().to_string(),
        "2026-01-15T08:00:00"
    );
    assert_eq!(found[0].estimated_seconds(), Some(2700));
    assert_eq!(found[1].estimated_seconds(), None);
    round_trips(&found, &list);

    let w = client
        .workout(WorkoutId::new(8_000_000_001).unwrap())
        .await
        .unwrap();
    assert_eq!(w.name(), Some("Synthetic Intervals"));
    assert_eq!(w.description(), Some("Synthetic description"));
    assert_eq!(w.segments().count(), 1);
    // Top-level steps: the repeat block counts once.
    assert_eq!(w.steps().count(), 3);
    round_trips(&w, &one);
}

#[tokio::test]
async fn the_original_file_comes_back_as_sent() {
    let server = MockServer::start().await;
    let bytes = b"PK\x03\x04synthetic-zip-bytes".to_vec();
    Mock::given(method("GET"))
        .and(path("/download-service/files/activity/6000000002"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
        .expect(1)
        .mount(&server)
        .await;
    let found = logged_in(&server)
        .original_zip(ActivityId::new(6_000_000_002).unwrap())
        .await
        .unwrap();
    assert_eq!(found, bytes);
}

#[tokio::test]
async fn a_display_name_is_one_encoded_path_segment() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/userprofile-service/socialProfile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"displayName": "a/b c"})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/wellness-service/wellness/dailyHeartRate/a%2Fb%20c"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"restingHeartRate": 50})))
        .expect(1)
        .mount(&server)
        .await;
    let h = logged_in(&server)
        .heart_rates(day())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(h.resting(), Some(50));
}
