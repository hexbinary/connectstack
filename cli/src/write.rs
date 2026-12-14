//! The write commands (ADR-0004 §7): refused in read-only mode,
//! rehearsable with `--dry-run`, confirmed with `--yes` where they replace
//! a whole state, recorded in the audit log, and always printing their
//! runnable `undo`.

use std::io::{Read as _, Write as _};
use std::path::Path;

use connectstack::activities::ExerciseSets;
use connectstack::training::HrZones;
use connectstack::{Client, Timestamp, Undo, Written};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::args::{ActivitiesCommand, Confirm, TrainingCommand, WorkoutsCommand};
use crate::cache;
use crate::dates;
use crate::fail::CliError;
use crate::output::Output;
use crate::paths::{self, Paths};

pub(crate) struct Writer<'a> {
    pub(crate) client: &'a Client,
    pub(crate) paths: &'a Paths,
    pub(crate) out: &'a Output,
    pub(crate) read_only: bool,
}

/// Reads a JSON file, or standard input for `-`.
fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, CliError> {
    let text = if path == Path::new("-") {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|err| CliError::local("reading standard input", &err))?;
        text
    } else {
        std::fs::read_to_string(path).map_err(|err| CliError::local("reading --from", &err))?
    };
    serde_json::from_str(&text).map_err(|err| {
        // The parser's position, not its message: a message can quote the
        // file's contents.
        CliError::invalid_input(
            "--from",
            format!(
                "not the JSON expected (line {}, column {}): {:?}",
                err.line(),
                err.column(),
                err.classify()
            ),
        )
    })
}

fn to_value<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

impl Writer<'_> {
    /// Refuses a write in read-only mode; a dry run is allowed.
    fn allow(&self, action: &str, dry_run: bool) -> Result<(), CliError> {
        if self.read_only && !dry_run {
            self.audit(action, &json!({}), "refused: read-only");
            return Err(CliError::write_not_allowed(action));
        }
        Ok(())
    }

    fn confirm(confirm: &Confirm, dry_run: bool) -> Result<(), CliError> {
        if confirm.yes || dry_run {
            Ok(())
        } else {
            Err(CliError::invalid_input(
                "--yes",
                "this replaces a whole state: add --yes (or --dry-run to see the change)",
            ))
        }
    }

    /// One line in the audit log: time, action, ids, outcome. No values.
    fn audit(&self, action: &str, ids: &Value, outcome: &str) {
        let line = json!({
            "at": Timestamp::now().to_string(),
            "action": action,
            "ids": ids,
            "outcome": outcome,
        });
        let path = self.paths.state_dir.join("audit.jsonl");
        let _ = paths::private_dir(&self.paths.state_dir);
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        if let Ok(mut file) = options.open(path) {
            let _ = writeln!(file, "{line}");
        }
    }

    /// Prints what a dry run found, and records it.
    fn dry(&self, action: &str, changed: &str, ids: &Value, before: &Value, would: &Value) {
        self.audit(action, ids, "dry_run");
        self.out.write_report(
            &json!({ "write": {
                "performed": false,
                "action": action,
                "changed": changed,
                "before": before,
                "would": would,
            }}),
            false,
        );
    }

    /// Runs a write, records its outcome, empties the cache (its entries
    /// may be stale now), and prints the report.
    fn done<T: Serialize>(
        &self,
        action: &str,
        changed: &str,
        ids: &Value,
        result: Result<Written<T>, connectstack::Error>,
    ) -> Result<(), CliError> {
        let _ = cache::clear(self.paths);
        let written = match result {
            Ok(written) => written,
            Err(err) => {
                let err = CliError::from(err);
                self.audit(action, ids, &format!("failed: {}", err.kind()));
                return Err(err);
            }
        };
        self.audit(
            action,
            ids,
            if written.verified {
                "ok"
            } else {
                "ok, unverified"
            },
        );
        self.out.write_report(
            &json!({ "write": {
                "performed": true,
                "action": action,
                "changed": changed,
                "before": to_value(&written.before),
                "after": to_value(&written.after),
                "verified": written.verified,
                "undo": to_value(&written.undo),
            }}),
            true,
        );
        Ok(())
    }

    pub(crate) async fn training(&self, command: TrainingCommand) -> Result<(), CliError> {
        let TrainingCommand::ZonesSet {
            from,
            confirm,
            write,
        } = command
        else {
            return Err(CliError::internal("a read reached the writer"));
        };
        let action = "training.zones-set";
        self.allow(action, write.dry_run)?;
        Self::confirm(&confirm, write.dry_run)?;
        let zones: Vec<HrZones> = read_json(&from)?;
        let ids = json!({});
        let changed = "your heart-rate zones, every sport";
        if write.dry_run {
            let before = self.client.hr_zones().await?;
            self.dry(action, changed, &ids, &to_value(&before), &to_value(&zones));
            return Ok(());
        }
        let result = self.client.set_hr_zones(&zones).await;
        self.done(action, changed, &ids, result)
    }

    pub(crate) async fn activities(&self, command: ActivitiesCommand) -> Result<(), CliError> {
        let ActivitiesCommand::SetsSet {
            from,
            confirm,
            write,
        } = command
        else {
            return Err(CliError::internal("a read reached the writer"));
        };
        let action = "activities.sets-set";
        self.allow(action, write.dry_run)?;
        Self::confirm(&confirm, write.dry_run)?;
        let sets: ExerciseSets = read_json(&from)?;
        let ids = json!({ "activity": sets.id() });
        let changed = "every exercise set of the activity";
        if write.dry_run {
            let before = self.client.exercise_sets(sets.id()).await?;
            self.dry(action, changed, &ids, &to_value(&before), &to_value(&sets));
            return Ok(());
        }
        let result = self.client.set_exercise_sets(&sets).await;
        self.done(action, changed, &ids, result)
    }

    pub(crate) async fn workouts(&self, command: WorkoutsCommand) -> Result<(), CliError> {
        match command {
            WorkoutsCommand::Create { from, write } => {
                let action = "workouts.create";
                self.allow(action, write.dry_run)?;
                let workout: Value = read_json(&from)?;
                let ids = json!({});
                let changed = "a new workout in your library";
                if write.dry_run {
                    self.dry(action, changed, &ids, &Value::Null, &workout);
                    return Ok(());
                }
                let result = self.client.create_workout(&workout).await;
                self.done(action, changed, &ids, result)
            }
            WorkoutsCommand::Delete { id, write } => {
                let action = "workouts.delete";
                self.allow(action, write.dry_run)?;
                let ids = json!({ "workout": id });
                let changed = "removes the workout from your library";
                if write.dry_run {
                    let before = self.client.workout(id).await?;
                    self.dry(action, changed, &ids, &to_value(&before), &Value::Null);
                    return Ok(());
                }
                let result = self.client.delete_workout(id).await;
                self.done(action, changed, &ids, result)
            }
            WorkoutsCommand::Schedule { id, date, write } => {
                let action = "workouts.schedule";
                self.allow(action, write.dry_run)?;
                let date = dates::day(&date, "--date")?;
                let ids = json!({ "workout": id, "date": date.to_string() });
                let changed = "adds the workout to your calendar";
                if write.dry_run {
                    self.client.workout(id).await?;
                    self.dry(action, changed, &ids, &Value::Null, &ids);
                    return Ok(());
                }
                let result = self.client.schedule_workout(id, date).await;
                self.done(action, changed, &ids, result)
            }
            WorkoutsCommand::Unschedule { id, write } => {
                let action = "workouts.unschedule";
                self.allow(action, write.dry_run)?;
                let ids = json!({ "schedule": id });
                let changed = "removes the entry from your calendar";
                if write.dry_run {
                    let before = self.client.scheduled_workout(id).await?;
                    self.dry(action, changed, &ids, &to_value(&before), &Value::Null);
                    return Ok(());
                }
                let result = self.client.unschedule_workout(id).await;
                self.done(action, changed, &ids, result)
            }
            WorkoutsCommand::Send { id, device, write } => {
                let action = "workouts.send";
                self.allow(action, write.dry_run)?;
                let ids = json!({ "workout": id, "device": device });
                let changed = "queues the workout for the device's next sync (unverified)";
                if write.dry_run {
                    let workout = self.client.workout(id).await?;
                    let device = match device {
                        Some(device) => Some(device),
                        None => self
                            .client
                            .device_last_used()
                            .await?
                            .and_then(|d| d.device_id()),
                    };
                    self.dry(
                        action,
                        changed,
                        &ids,
                        &Value::Null,
                        &json!({ "workout": workout.name(), "device": device }),
                    );
                    return Ok(());
                }
                let result = self.client.send_workout_to_device(id, device).await;
                self.done(action, changed, &ids, result)
            }
            _ => Err(CliError::internal("a read reached the writer")),
        }
    }

    pub(crate) async fn undo(&self, from: &Path, dry_run: bool) -> Result<(), CliError> {
        let action = "undo";
        self.allow(action, dry_run)?;
        let document: Value = read_json(from)?;
        // A write's report, a not_reflected error, or the undo itself.
        let undo = document
            .pointer("/write/undo")
            .or_else(|| document.get("undo"))
            .unwrap_or(&document)
            .clone();
        if undo.is_null() {
            return Err(CliError::invalid_input("--from", "this write has no undo"));
        }
        let undo: Undo = serde_json::from_value(undo).map_err(|_| {
            CliError::invalid_input("--from", "no undo here: expected a write's output")
        })?;
        let ids = json!({ "undo": to_value(&undo).get("action") });
        let changed = "reverses an earlier write";
        if dry_run {
            self.dry(action, changed, &ids, &Value::Null, &to_value(&undo));
            return Ok(());
        }
        let _ = cache::clear(self.paths);
        match self.client.undo(&undo).await {
            Ok(()) => {
                self.audit(action, &ids, "ok");
                self.out.write_report(
                    &json!({ "write": {
                        "performed": true,
                        "action": action,
                        "changed": changed,
                        "undone": to_value(&undo),
                        "verified": true,
                    }}),
                    true,
                );
                Ok(())
            }
            Err(err) => {
                let err = CliError::from(err);
                self.audit(action, &ids, &format!("failed: {}", err.kind()));
                Err(err)
            }
        }
    }
}
