//! A live check of every verified write, each undone (ADR-0002 §6).
//! **Writes to the account, then puts everything back.** Never in CI.
//!
//! 1. Creates a workout named `connectstack live check`, schedules it 60
//!    days ahead, unschedules it, deletes it.
//! 2. Writes the heart-rate zones back unchanged.
//! 3. Writes one strength activity's exercise sets back unchanged (the
//!    most recent within `--strength-from`, default 120 days back).
//!
//! Sending a workout to a device is not checked here: it reaches the
//! watch at its next sync and cannot be taken back from the library.
//!
//! Uses the saved session with no password, so it never logs in. Prints
//! outcomes and field names, never values.
//!
//! ```sh
//! export CONNECTSTACK_IDENTITY=~/.config/connectstack/identity.json
//! export CONNECTSTACK_SESSION=~/.config/connectstack/session.json
//! cargo run --example writes -- --yes-write
//! ```

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::path::PathBuf;
use std::process::ExitCode;

use connectstack::activities::ActivityQuery;
use connectstack::object::Fields;
use connectstack::store::FileStore;
use connectstack::{AppIdentity, Client, DateRange, Error};
use serde_json::json;

const NAME: &str = "connectstack live check";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    if !std::env::args().any(|a| a == "--yes-write") {
        eprintln!("this writes to the account (and undoes it); pass --yes-write");
        return ExitCode::FAILURE;
    }
    match run().await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("stopped: {err}");
            ExitCode::FAILURE
        }
    }
}

fn names(fields: Fields<'_>) -> String {
    let mut names: Vec<&str> = fields.names().collect();
    names.sort_unstable();
    names.join(", ")
}

#[allow(
    clippy::too_many_lines,
    reason = "a linear script: each write, then its undo"
)]
async fn run() -> Result<bool, Box<dyn std::error::Error>> {
    let identity = AppIdentity::from_json(&std::fs::read(env_path("CONNECTSTACK_IDENTITY")?)?)?;
    let client = Client::builder(identity)
        .token_store(FileStore::new(env_path("CONNECTSTACK_SESSION")?))
        .build()?;
    let mut ok = true;

    // 1. A workout's whole life.
    let workout = json!({
        "workoutName": NAME,
        "description": "Created and deleted by connectstack's live check.",
        "sportType": {"sportTypeId": 1, "sportTypeKey": "running", "displayOrder": 1},
        "workoutSegments": [{
            "segmentOrder": 1,
            "sportType": {"sportTypeId": 1, "sportTypeKey": "running", "displayOrder": 1},
            "workoutSteps": [{
                "type": "ExecutableStepDTO",
                "stepId": null,
                "stepOrder": 1,
                "stepType": {"stepTypeId": 1, "stepTypeKey": "warmup", "displayOrder": 1},
                "childStepId": null,
                "endCondition": {"conditionTypeId": 2, "conditionTypeKey": "time", "displayOrder": 2, "displayable": true},
                "endConditionValue": 600.0,
                "targetType": {"workoutTargetTypeId": 1, "workoutTargetTypeKey": "no.target", "displayOrder": 1}
            }]
        }]
    });
    let created = client.create_workout(&workout).await?;
    let Some(new) = created.after else {
        return Err("created workout not returned".into());
    };
    println!("create_workout       ok verified {}", created.verified);
    let id = new.id();

    let day = jiff::tz::Offset::UTC
        .to_datetime(connectstack::Timestamp::now())
        .date()
        .checked_add(jiff::Span::new().days(60))?;
    match client.schedule_workout(id, day).await {
        Ok(scheduled) => {
            let entry = scheduled.after.ok_or("schedule entry not returned")?;
            println!("schedule_workout     ok verified {}", scheduled.verified);
            println!("  entry fields: {}", names(entry.fields()));
            match client.unschedule_workout(entry.id()).await {
                Ok(removed) => println!(
                    "unschedule_workout   ok verified {} undo {}",
                    removed.verified,
                    removed.undo.is_some()
                ),
                Err(err) => {
                    ok = false;
                    println!("unschedule_workout   FAIL {err}");
                    println!("  MANUAL CLEANUP: remove '{NAME}' from the calendar on {day}");
                }
            }
        }
        Err(err) => {
            ok = false;
            println!("schedule_workout     FAIL {err}");
            if let Error::NotReflected {
                undo: Some(undo), ..
            } = &err
            {
                let undone = client.undo(undo).await;
                println!("  undo: {}", if undone.is_ok() { "done" } else { "FAILED" });
            }
        }
    }

    match client.delete_workout(id).await {
        Ok(deleted) => println!(
            "delete_workout       ok verified {} undo {}",
            deleted.verified,
            deleted.undo.is_some()
        ),
        Err(err) => {
            ok = false;
            println!("delete_workout       FAIL {err}");
            println!("  MANUAL CLEANUP: delete the workout '{NAME}'");
        }
    }

    // 2. Heart-rate zones, written back as they are.
    let zones = client.hr_zones().await?;
    match client.set_hr_zones(&zones).await {
        Ok(written) => println!(
            "set_hr_zones         ok verified {} ({} sports, unchanged)",
            written.verified,
            zones.len()
        ),
        Err(err) => {
            ok = false;
            println!("set_hr_zones         FAIL {err}");
            if let Error::NotReflected {
                undo: Some(undo), ..
            } = &err
            {
                let undone = client.undo(undo).await;
                println!("  undo: {}", if undone.is_ok() { "done" } else { "FAILED" });
            }
        }
    }

    // 3. One strength activity's sets, written back as they are.
    let today = jiff::tz::Offset::UTC
        .to_datetime(connectstack::Timestamp::now())
        .date();
    let range = DateRange::new(today.checked_sub(jiff::Span::new().days(120))?, today)?;
    // Garmin's list filter rejects this type key (HTTP 400); filter here.
    let recent = client
        .activities(&ActivityQuery::latest(100).within(range))
        .await?;
    match recent
        .iter()
        .find(|a| a.type_key() == Some("strength_training"))
    {
        None => println!("set_exercise_sets    skip no strength activity in 120 days"),
        Some(activity) => {
            let sets = client.exercise_sets(activity.id()).await?;
            match client.set_exercise_sets(&sets).await {
                Ok(written) => println!(
                    "set_exercise_sets    ok verified {} ({} sets, unchanged)",
                    written.verified,
                    sets.sets().count()
                ),
                Err(err) => {
                    ok = false;
                    println!("set_exercise_sets    FAIL {err}");
                    if let Error::NotReflected {
                        undo: Some(undo), ..
                    } = &err
                    {
                        let undone = client.undo(undo).await;
                        println!("  undo: {}", if undone.is_ok() { "done" } else { "FAILED" });
                    }
                }
            }
        }
    }

    println!("\n{} API requests", client.requests_made());
    Ok(ok)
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
