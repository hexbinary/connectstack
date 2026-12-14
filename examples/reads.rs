//! Calls every typed read once and reports, per accessor, whether a value
//! came back: a live check that the library decodes Garmin's real answers
//! (ADR-0002 §10). **Read-only. Prints `some` / `none` and counts, never a
//! value.** Never in CI.
//!
//! Uses the saved session with no password, so it never logs in.
//!
//! ```sh
//! export CONNECTSTACK_IDENTITY=~/.config/connectstack/identity.json
//! export CONNECTSTACK_SESSION=~/.config/connectstack/session.json
//! cargo run --example reads 2026-12-13
//! ```

#![allow(clippy::print_stdout, clippy::print_stderr)]
// A report script: uniform closures read better than a mix of closures and
// method paths, and `s` takes each accessor's result as it comes.
#![allow(
    clippy::redundant_closure_for_method_calls,
    clippy::needless_pass_by_value
)]

use std::path::PathBuf;
use std::process::ExitCode;

use connectstack::activities::{ActivityQuery, DetailsOptions};
use connectstack::store::FileStore;
use connectstack::{AppIdentity, Client, Date, DateRange};

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(0) => ExitCode::SUCCESS,
        Ok(failures) => {
            eprintln!("{failures} call(s) failed");
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!("stopped: {err}");
            ExitCode::FAILURE
        }
    }
}

/// `some` or `none`: whether an accessor found a value.
fn s<T>(value: Option<T>) -> &'static str {
    if value.is_some() { "some" } else { "none" }
}

/// Prints one call's outcome; counts failures.
macro_rules! check {
    ($failures:ident, $name:literal, $call:expr, |$v:ident| $report:expr) => {
        match $call.await {
            Ok($v) => println!("{:<22} ok   {}", $name, $report),
            Err(err) => {
                $failures += 1;
                println!("{:<22} FAIL {err}", $name);
            }
        }
    };
}

#[allow(
    clippy::too_many_lines,
    reason = "a linear script: one call per method"
)]
async fn run() -> Result<u32, Box<dyn std::error::Error>> {
    let identity = AppIdentity::from_json(&std::fs::read(env_path("CONNECTSTACK_IDENTITY")?)?)?;
    let client = Client::builder(identity)
        .token_store(FileStore::new(env_path("CONNECTSTACK_SESSION")?))
        .build()?;
    let date: Date = std::env::args().nth(1).ok_or("give a date")?.parse()?;
    let month = DateRange::new(date.checked_sub(jiff::Span::new().days(30))?, date)?;
    let day = DateRange::day(date);
    let mut failures = 0;

    check!(
        failures,
        "social_profile",
        client.social_profile(),
        |p| format!(
            "display_name {} full_name {}",
            s(p.display_name()),
            s(p.full_name())
        )
    );
    check!(
        failures,
        "user_settings",
        client.user_settings(),
        |u| format!("{} fields", u.fields().names().count())
    );
    let mut device = None;
    check!(failures, "devices", client.devices(), |list| {
        device = list.first().map(connectstack::devices::Device::id);
        format!(
            "{} devices; first: name {} product {} status {} firmware {} primary {} registered {}",
            list.len(),
            s(list.first().and_then(|d| d.display_name())),
            s(list.first().and_then(|d| d.product_name())),
            s(list.first().and_then(|d| d.status())),
            s(list.first().and_then(|d| d.firmware())),
            s(list.first().and_then(|d| d.is_primary())),
            s(list.first().and_then(|d| d.registered())),
        )
    });
    if let Some(id) = device {
        check!(
            failures,
            "device_settings",
            client.device_settings(id),
            |d| format!("{} fields", d.fields().names().count())
        );
    }
    check!(
        failures,
        "device_last_used",
        client.device_last_used(),
        |d| format!(
            "present {} device_id {} name {} last_upload {}",
            s(d.as_ref()),
            s(d.as_ref().and_then(|d| d.device_id())),
            s(d.as_ref().and_then(|d| d.name())),
            s(d.as_ref().and_then(|d| d.last_upload())),
        )
    );

    check!(failures, "daily_summary", client.daily_summary(date), |d| {
        let d = d.as_ref();
        format!(
            "present {} date {} steps {} distance {} rhr {} stress {} bb_high {} kcal {} sleep {}",
            s(d),
            s(d.and_then(|d| d.date())),
            s(d.and_then(|d| d.steps())),
            s(d.and_then(|d| d.distance_meters())),
            s(d.and_then(|d| d.resting_heart_rate())),
            s(d.and_then(|d| d.average_stress())),
            s(d.and_then(|d| d.body_battery_range().1)),
            s(d.and_then(|d| d.total_kilocalories())),
            s(d.and_then(|d| d.sleeping_seconds())),
        )
    });
    check!(failures, "sleep", client.sleep(date), |d| {
        let d = d.as_ref();
        format!(
            "present {} date {} start {} end {} seconds {} deep {} rem {} score {} rhr {} hrv {}",
            s(d),
            s(d.and_then(|d| d.date())),
            s(d.and_then(|d| d.start())),
            s(d.and_then(|d| d.end())),
            s(d.and_then(|d| d.sleep_seconds())),
            s(d.and_then(|d| d.stage_seconds().deep)),
            s(d.and_then(|d| d.stage_seconds().rem)),
            s(d.and_then(|d| d.score())),
            s(d.and_then(|d| d.resting_heart_rate())),
            s(d.and_then(|d| d.average_overnight_hrv())),
        )
    });
    check!(failures, "hrv", client.hrv(date), |d| {
        let d = d.as_ref();
        format!(
            "present {} last_night {} weekly {} status {} readings {}",
            s(d),
            s(d.and_then(|d| d.last_night_average())),
            s(d.and_then(|d| d.weekly_average())),
            s(d.and_then(|d| d.status())),
            d.map_or(0, |d| d.reading_count()),
        )
    });
    check!(
        failures,
        "body_battery",
        client.body_battery(day),
        |list| format!(
            "{} days; first: date {} charged {} drained {} samples {}",
            list.len(),
            s(list.first().and_then(|d| d.date())),
            s(list.first().and_then(|d| d.charged())),
            s(list.first().and_then(|d| d.drained())),
            list.first().map_or(0, |d| d.samples().len()),
        )
    );
    check!(failures, "stress", client.stress(date), |d| {
        let d = d.as_ref();
        let samples = d.map(|d| d.samples()).unwrap_or_default();
        format!(
            "present {} date {} average {} max {} samples {} with_value {}",
            s(d),
            s(d.and_then(|d| d.date())),
            s(d.and_then(|d| d.average())),
            s(d.and_then(|d| d.max())),
            samples.len(),
            samples.iter().filter(|x| x.value.is_some()).count(),
        )
    });
    check!(failures, "heart_rates", client.heart_rates(date), |d| {
        let d = d.as_ref();
        format!(
            "present {} date {} resting {} avg7 {} max {} samples {}",
            s(d),
            s(d.and_then(|d| d.date())),
            s(d.and_then(|d| d.resting())),
            s(d.and_then(|d| d.resting_seven_day_average())),
            s(d.and_then(|d| d.range().1)),
            d.map_or(0, |d| d.samples().len()),
        )
    });
    check!(failures, "weigh_ins", client.weigh_ins(month), |w| {
        let first = w.entries().next();
        format!(
            "{} entries; first: date {} at {} kg {} bmi {} fat {} source {}",
            w.entries().count(),
            s(first.and_then(|e| e.date())),
            s(first.and_then(|e| e.at())),
            s(first.and_then(|e| e.weight_kg())),
            s(first.and_then(|e| e.bmi())),
            s(first.and_then(|e| e.body_fat_percent())),
            s(first.and_then(|e| e.source())),
        )
    });

    check!(
        failures,
        "training_readiness",
        client.training_readiness(date),
        |list| format!(
            "{} entries; first: date {} at {} score {} level {} recovery {}",
            list.len(),
            s(list.first().and_then(|r| r.date())),
            s(list.first().and_then(|r| r.at())),
            s(list.first().and_then(|r| r.score())),
            s(list.first().and_then(|r| r.level())),
            s(list.first().and_then(|r| r.recovery_minutes())),
        )
    );
    check!(
        failures,
        "training_status",
        client.training_status(date),
        |t| format!(
            "present {} devices {} phrase {}",
            s(t.as_ref()),
            t.as_ref().map_or(0, |t| t.latest().count()),
            s(t.as_ref().and_then(|t| t.status_phrase())),
        )
    );
    check!(
        failures,
        "max_metrics (30 d)",
        client.max_metrics(month),
        |list| format!(
            "{} days; first: date {} vo2 {} cycling {}",
            list.len(),
            s(list.first().and_then(|m| m.date())),
            s(list.first().and_then(|m| m.vo2_max())),
            s(list.first().and_then(|m| m.cycling_vo2_max())),
        )
    );
    check!(failures, "hr_zones", client.hr_zones(), |list| format!(
        "{} sports; first: sport {} method {} floors {} max {} resting {} lthr {}",
        list.len(),
        s(list.first().and_then(|z| z.sport())),
        s(list.first().and_then(|z| z.method())),
        list.first()
            .map_or(0, |z| z.floors().iter().flatten().count()),
        s(list.first().and_then(|z| z.max_heart_rate())),
        s(list.first().and_then(|z| z.resting_heart_rate())),
        s(list.first().and_then(|z| z.lactate_threshold())),
    ));

    let mut first = None;
    let mut strength = None;
    check!(
        failures,
        "activities (30 d)",
        client.activities(&ActivityQuery::latest(50).within(month)),
        |list| {
            first = list
                .first()
                .map(connectstack::activities::ActivitySummary::id);
            strength = list
                .iter()
                .find(|a| a.type_key() == Some("strength_training"))
                .map(connectstack::activities::ActivitySummary::id);
            let a = list.first();
            format!(
                "{} activities; first: name {} type {} start {} local {} duration {} distance {} hr {} kcal {} device {}",
                list.len(),
                s(a.and_then(|a| a.name())),
                s(a.and_then(|a| a.type_key())),
                s(a.and_then(|a| a.start())),
                s(a.and_then(|a| a.start_local())),
                s(a.and_then(|a| a.duration_seconds())),
                s(a.and_then(|a| a.distance_meters())),
                s(a.and_then(|a| a.average_heart_rate())),
                s(a.and_then(|a| a.calories())),
                s(a.and_then(|a| a.device_id())),
            )
        }
    );
    check!(
        failures,
        "activities_between",
        client.activities_between(month),
        |list| format!("{} activities", list.len())
    );
    if let Some(id) = first {
        check!(failures, "activity", client.activity(id), |a| format!(
            "name {} type {} start {} local {} tz {} duration {} distance {} hr {} kcal {} device {}",
            s(a.name()),
            s(a.type_key()),
            s(a.start()),
            s(a.start_local()),
            s(a.time_zone()),
            s(a.duration_seconds()),
            s(a.distance_meters()),
            s(a.average_heart_rate()),
            s(a.calories()),
            s(a.device_id()),
        ));
        check!(
            failures,
            "activity_details",
            client.activity_details(id, DetailsOptions::samples_only(50)),
            |d| format!(
                "{} metrics, {} samples, heart rate series {}",
                d.metric_keys().len(),
                d.sample_count(),
                d.series("directHeartRate")
                    .map_or(0, |v| v.iter().flatten().count()),
            )
        );
        check!(
            failures,
            "activity_splits",
            client.activity_splits(id),
            |sp| format!("{} laps", sp.laps().count())
        );
        check!(
            failures,
            "original_zip",
            client.original_zip(id),
            |z| format!("{} bytes, zip {}", z.len(), z.starts_with(b"PK\x03\x04"))
        );
        // A FIT file says `.FIT` at bytes 8..12 of its header.
        #[cfg(feature = "fit-unzip")]
        check!(
            failures,
            "original_file",
            client.original_file(id),
            |f| format!(
                "{} bytes, FIT header {}",
                f.len(),
                f.get(8..12) == Some(b".FIT")
            )
        );
    }
    match strength {
        Some(id) => check!(failures, "exercise_sets", client.exercise_sets(id), |e| {
            let first = e.sets().find(|x| !x.is_rest());
            format!(
                "{} sets; first active: exercise {} reps {} weight {} duration {} start {}",
                e.sets().count(),
                s(first.and_then(|x| x.exercise())),
                s(first.and_then(|x| x.repetitions())),
                s(first.and_then(|x| x.weight())),
                s(first.and_then(|x| x.duration_seconds())),
                s(first.and_then(|x| x.start())),
            )
        }),
        None => println!(
            "{:<22} skip no strength activity in the 30 days",
            "exercise_sets"
        ),
    }

    let mut workout = None;
    check!(failures, "workouts", client.workouts(0, 10), |list| {
        workout = list.first().map(connectstack::workouts::WorkoutSummary::id);
        let w = list.first();
        format!(
            "{} workouts; first: name {} sport {} updated {} estimate {}",
            list.len(),
            s(w.and_then(|w| w.name())),
            s(w.and_then(|w| w.sport())),
            s(w.and_then(|w| w.updated())),
            s(w.and_then(|w| w.estimated_seconds())),
        )
    });
    if let Some(id) = workout {
        check!(failures, "workout", client.workout(id), |w| format!(
            "name {} sport {} description {} segments {} steps {}",
            s(w.name()),
            s(w.sport()),
            s(w.description()),
            w.segments().count(),
            w.steps().count(),
        ));
    }
    check!(failures, "exercises", client.exercises(), |c| format!(
        "{} exercises, {} categories, {} named, {} categories named, search 'bench press' {}",
        c.all().len(),
        c.categories().len(),
        c.all().iter().filter(|e| e.display_name.is_some()).count(),
        c.all()
            .iter()
            .filter(|e| e.category_display_name.is_some())
            .count(),
        c.search("bench press").len(),
    ));
    println!("\n{} API requests", client.requests_made());
    Ok(failures)
}

fn env_path(name: &str) -> Result<PathBuf, String> {
    let value = std::env::var(name).map_err(|_| format!("set {name}"))?;
    Ok(match value.strip_prefix("~/") {
        Some(rest) => {
            PathBuf::from(std::env::var("HOME").map_err(|_| "HOME is not set")?).join(rest)
        }
        None => PathBuf::from(value),
    })
}
