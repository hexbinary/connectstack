//! The read commands: fetch (through the cache), then a short summary of
//! named values with Garmin's object beside it for `--fields`
//! (ADR-0004 §3).

use connectstack::activities::{ActivityQuery, DetailsOptions};
use connectstack::exercises::Exercise;
use connectstack::object::Fields;
use connectstack::{Client, Date, Sample, Timestamp};
use serde::Serialize;
use serde_json::{Value, json};

use crate::args::{
    ActivitiesCommand, DevicesCommand, ExercisesCommand, Paging, Samples, TrainingCommand,
    WellnessCommand, WorkoutsCommand,
};
use crate::cache::{self, Cache, Ttl};
use crate::dates;
use crate::fail::{CliError, exit};
use crate::output::Output;
use crate::view::{self, List, Shown};

/// The context every read needs.
pub(crate) struct Reader<'a> {
    pub(crate) client: &'a Client,
    pub(crate) cache: &'a Cache,
    pub(crate) out: &'a Output,
}

fn shown<T: Serialize>(summary: Value, value: &T) -> Result<Shown, CliError> {
    Ok(Shown::new(summary, view::json(value)?))
}

fn time(at: Option<Timestamp>) -> Value {
    at.map_or(Value::Null, |t| json!(t.to_string()))
}

fn text<T: ToString>(value: Option<T>) -> Value {
    value.map_or(Value::Null, |v| json!(v.to_string()))
}

/// Time series for output: every `every`th reading, as `[time, value]`.
fn series(samples: &[Sample], every: u32) -> Value {
    let step = usize::try_from(every).unwrap_or(1).max(1);
    Value::Array(
        samples
            .iter()
            .step_by(step)
            .map(|s| json!([s.at.to_string(), s.value]))
            .collect(),
    )
}

fn with_samples(mut summary: Value, samples: &[Sample], flags: &Samples) -> Value {
    if let Value::Object(map) = &mut summary {
        map.insert("sample_count".to_owned(), json!(samples.len()));
        if flags.samples {
            map.insert("samples".to_owned(), series(samples, flags.every));
        }
    }
    summary
}

/// An empty day: an object saying so, rather than an error.
fn no_data(date: Date) -> Shown {
    Shown::new(
        json!({ "date": date.to_string(), "data": false }),
        Value::Null,
    )
}

impl Reader<'_> {
    pub(crate) async fn profile(&self) -> Result<(), CliError> {
        let (p, at) = self
            .cache
            .get_or("profile", cache::HOUR, self.client.social_profile())
            .await?;
        let summary = json!({ "display_name": p.display_name(), "full_name": p.full_name() });
        self.out.item(shown(summary, &p)?, at)
    }

    pub(crate) async fn settings(&self) -> Result<(), CliError> {
        let (s, at) = self
            .cache
            .get_or("settings", cache::HOUR, self.client.user_settings())
            .await?;
        let data = s.fields().object("userData");
        let get = |f: fn(Fields<'_>) -> Value| data.map_or(Value::Null, f);
        let summary = json!({
            "measurement_system": get(|d| json!(d.text("measurementSystem"))),
            "first_day_of_week": get(|d| json!(d.object("firstDayOfWeek").and_then(|w| w.text("dayName")))),
            "lactate_threshold_hr": get(|d| json!(d.int("lactateThresholdHeartRate"))),
            "available_training_days": get(|d| d.get("availableTrainingDays").cloned().unwrap_or(Value::Null)),
        });
        self.out.item(shown(summary, &s)?, at)
    }

    pub(crate) async fn devices(&self, command: DevicesCommand) -> Result<(), CliError> {
        match command {
            DevicesCommand::List => {
                let (devices, at) = self
                    .cache
                    .get_or("devices", cache::HOUR, self.client.devices())
                    .await?;
                let items = devices
                    .iter()
                    .map(|d| {
                        shown(
                            json!({
                                "id": d.id(),
                                "name": d.display_name(),
                                "product": d.product_name(),
                                "status": d.status(),
                                "primary": d.is_primary(),
                                "firmware": d.firmware(),
                            }),
                            d,
                        )
                    })
                    .collect::<Result<_, _>>()?;
                self.out.list(List { items, next: None }, at)
            }
            DevicesCommand::Settings { id } => {
                let (s, at) = self
                    .cache
                    .get_or(
                        &format!("device-settings {id}"),
                        cache::HOUR,
                        self.client.device_settings(id),
                    )
                    .await?;
                let summary = json!({
                    "device_id": id,
                    "field_count": s.fields().names().count(),
                    "hint": "pick fields with --fields, or print all with --fields all",
                });
                self.out.item(shown(summary, &s)?, at)
            }
            DevicesCommand::LastUsed => {
                let (d, at) = self
                    .cache
                    .get_or(
                        "device-last-used",
                        cache::MINUTES_5,
                        self.client.device_last_used(),
                    )
                    .await?;
                let Some(d) = d else {
                    return self
                        .out
                        .item(Shown::new(json!({ "device_id": null }), Value::Null), at);
                };
                let summary = json!({
                    "device_id": d.device_id(),
                    "name": d.name(),
                    "last_upload": time(d.last_upload()),
                });
                self.out.item(shown(summary, &d)?, at)
            }
        }
    }

    #[allow(clippy::too_many_lines, reason = "one match arm per command")]
    pub(crate) async fn wellness(&self, command: WellnessCommand) -> Result<(), CliError> {
        match command {
            WellnessCommand::Summary { day } => {
                let date = dates::day(&day.date, "--date")?;
                let (d, at) = self
                    .cache
                    .get_or(
                        &format!("summary {date}"),
                        dates::ttl_for(date),
                        self.client.daily_summary(date),
                    )
                    .await?;
                let Some(d) = d else {
                    return self.out.item(no_data(date), at);
                };
                let (min_hr, max_hr) = d.heart_rate_range();
                let (bb_low, bb_high) = d.body_battery_range();
                let (moderate, vigorous) = d.intensity_minutes();
                let summary = json!({
                    "date": text(d.date()),
                    "steps": d.steps(),
                    "distance_m": d.distance_meters(),
                    "resting_hr": d.resting_heart_rate(),
                    "min_hr": min_hr,
                    "max_hr": max_hr,
                    "stress_avg": d.average_stress(),
                    "body_battery_low": bb_low,
                    "body_battery_high": bb_high,
                    "kcal_total": d.total_kilocalories(),
                    "kcal_active": d.active_kilocalories(),
                    "intensity_min_moderate": moderate,
                    "intensity_min_vigorous": vigorous,
                    "sleep_s": d.sleeping_seconds(),
                });
                self.out.item(shown(summary, &d)?, at)
            }
            WellnessCommand::Sleep { day } => {
                let date = dates::day(&day.date, "--date")?;
                let (s, at) = self
                    .cache
                    .get_or(
                        &format!("sleep {date}"),
                        dates::ttl_for(date),
                        self.client.sleep(date),
                    )
                    .await?;
                let Some(s) = s else {
                    return self.out.item(no_data(date), at);
                };
                let stages = s.stage_seconds();
                let summary = json!({
                    "date": text(s.date()),
                    "start": time(s.start()),
                    "end": time(s.end()),
                    "sleep_s": s.sleep_seconds(),
                    "deep_s": stages.deep,
                    "light_s": stages.light,
                    "rem_s": stages.rem,
                    "awake_s": stages.awake,
                    "score": s.score(),
                    "resting_hr": s.resting_heart_rate(),
                    "hrv_ms": s.average_overnight_hrv(),
                });
                self.out.item(shown(summary, &s)?, at)
            }
            WellnessCommand::Hrv { day } => {
                let date = dates::day(&day.date, "--date")?;
                let (h, at) = self
                    .cache
                    .get_or(
                        &format!("hrv {date}"),
                        dates::ttl_for(date),
                        self.client.hrv(date),
                    )
                    .await?;
                let Some(h) = h else {
                    return self.out.item(no_data(date), at);
                };
                let summary = json!({
                    "date": date.to_string(),
                    "last_night_ms": h.last_night_average(),
                    "weekly_avg_ms": h.weekly_average(),
                    "status": h.status(),
                    "readings": h.reading_count(),
                });
                self.out.item(shown(summary, &h)?, at)
            }
            WellnessCommand::BodyBattery { day, samples } => {
                let date = dates::day(&day.date, "--date")?;
                let (days, at) = self
                    .cache
                    .get_or(
                        &format!("body-battery {date}"),
                        dates::ttl_for(date),
                        self.client.body_battery(connectstack::DateRange::day(date)),
                    )
                    .await?;
                let Some(d) = days.first() else {
                    return self.out.item(no_data(date), at);
                };
                let summary = json!({
                    "date": text(d.date()),
                    "charged": d.charged(),
                    "drained": d.drained(),
                });
                let summary = with_samples(summary, &d.samples(), &samples);
                self.out.item(shown(summary, d)?, at)
            }
            WellnessCommand::Stress { day, samples } => {
                let date = dates::day(&day.date, "--date")?;
                let (s, at) = self
                    .cache
                    .get_or(
                        &format!("stress {date}"),
                        dates::ttl_for(date),
                        self.client.stress(date),
                    )
                    .await?;
                let Some(s) = s else {
                    return self.out.item(no_data(date), at);
                };
                let summary = json!({ "date": text(s.date()), "avg": s.average(), "max": s.max() });
                let summary = with_samples(summary, &s.samples(), &samples);
                self.out.item(shown(summary, &s)?, at)
            }
            WellnessCommand::HeartRate { day, samples } => {
                let date = dates::day(&day.date, "--date")?;
                let (h, at) = self
                    .cache
                    .get_or(
                        &format!("heart-rate {date}"),
                        dates::ttl_for(date),
                        self.client.heart_rates(date),
                    )
                    .await?;
                let Some(h) = h else {
                    return self.out.item(no_data(date), at);
                };
                let (min, max) = h.range();
                let summary = json!({
                    "date": text(h.date()),
                    "resting": h.resting(),
                    "resting_7d_avg": h.resting_seven_day_average(),
                    "min": min,
                    "max": max,
                });
                let summary = with_samples(summary, &h.samples(), &samples);
                self.out.item(shown(summary, &h)?, at)
            }
            WellnessCommand::WeighIns { range } => {
                let range = dates::range(range.from.as_deref(), &range.to)?;
                let (w, at) = self
                    .cache
                    .get_or(
                        &format!("weigh-ins {range}"),
                        dates::ttl_for_range(range),
                        self.client.weigh_ins(range),
                    )
                    .await?;
                let items = w
                    .entries()
                    .map(|e| {
                        Shown::new(
                            json!({
                                "date": text(e.date()),
                                "at": time(e.at()),
                                "weight_kg": e.weight_kg(),
                                "bmi": e.bmi(),
                                "body_fat_pct": e.body_fat_percent(),
                                "source": e.source(),
                            }),
                            Value::Object(e.fields().as_map().clone()),
                        )
                    })
                    .collect();
                self.out.list(List { items, next: None }, at)
            }
        }
    }

    #[allow(clippy::too_many_lines, reason = "one match arm per command")]
    pub(crate) async fn training(&self, command: TrainingCommand) -> Result<(), CliError> {
        match command {
            TrainingCommand::Readiness { day } => {
                let date = dates::day(&day.date, "--date")?;
                let (list, at) = self
                    .cache
                    .get_or(
                        &format!("readiness {date}"),
                        dates::ttl_for(date),
                        self.client.training_readiness(date),
                    )
                    .await?;
                let items = list
                    .iter()
                    .map(|r| {
                        shown(
                            json!({
                                "date": text(r.date()),
                                "at": time(r.at()),
                                "score": r.score(),
                                "level": r.level(),
                                "recovery_min": r.recovery_minutes(),
                            }),
                            r,
                        )
                    })
                    .collect::<Result<_, _>>()?;
                self.out.list(List { items, next: None }, at)
            }
            TrainingCommand::Status { day } => {
                let date = dates::day(&day.date, "--date")?;
                let (t, at) = self
                    .cache
                    .get_or(
                        &format!("training-status {date}"),
                        dates::ttl_for(date),
                        self.client.training_status(date),
                    )
                    .await?;
                let Some(t) = t else {
                    return self.out.item(no_data(date), at);
                };
                let summary = json!({
                    "date": date.to_string(),
                    "status": t.status_phrase(),
                    "devices": t.latest().count(),
                });
                self.out.item(shown(summary, &t)?, at)
            }
            TrainingCommand::Vo2max { range } => {
                let range = dates::range(range.from.as_deref(), &range.to)?;
                let (list, at) = self
                    .cache
                    .get_or(
                        &format!("vo2max {range}"),
                        dates::ttl_for_range(range),
                        self.client.max_metrics(range),
                    )
                    .await?;
                let items = list
                    .iter()
                    .map(|m| {
                        shown(
                            json!({
                                "date": text(m.date()),
                                "vo2max": m.vo2_max(),
                                "vo2max_cycling": m.cycling_vo2_max(),
                            }),
                            m,
                        )
                    })
                    .collect::<Result<_, _>>()?;
                self.out.list(List { items, next: None }, at)
            }
            TrainingCommand::Zones => {
                let (list, at) = self
                    .cache
                    .get_or("hr-zones", cache::HOUR, self.client.hr_zones())
                    .await?;
                let items = list
                    .iter()
                    .map(|z| {
                        shown(
                            json!({
                                "sport": z.sport(),
                                "method": z.method(),
                                "floors": z.floors(),
                                "max_hr": z.max_heart_rate(),
                                "resting_hr": z.resting_heart_rate(),
                                "lthr": z.lactate_threshold(),
                            }),
                            z,
                        )
                    })
                    .collect::<Result<_, _>>()?;
                self.out.list(List { items, next: None }, at)
            }
            TrainingCommand::ZonesSet { .. } => {
                Err(CliError::internal("a write reached the reader"))
            }
        }
    }

    #[allow(clippy::too_many_lines, reason = "one match arm per command")]
    pub(crate) async fn activities(&self, command: ActivitiesCommand) -> Result<(), CliError> {
        match command {
            ActivitiesCommand::List {
                from,
                to,
                activity_type,
                paging,
            } => self.activity_list(from, to, activity_type, &paging).await,
            ActivitiesCommand::Get { id } => {
                let (a, at) = self
                    .cache
                    .get_or(
                        &format!("activity {id}"),
                        Ttl::Forever,
                        self.client.activity(id),
                    )
                    .await?;
                let summary = json!({
                    "id": a.id(),
                    "name": a.name(),
                    "type": a.type_key(),
                    "start": time(a.start()),
                    "start_local": text(a.start_local()),
                    "time_zone": a.time_zone(),
                    "duration_s": a.duration_seconds(),
                    "distance_m": a.distance_meters(),
                    "avg_hr": a.average_heart_rate(),
                    "kcal": a.calories(),
                    "device_id": a.device_id(),
                });
                self.out.item(shown(summary, &a)?, at)
            }
            ActivitiesCommand::Details {
                id,
                max_samples,
                metrics,
                every,
            } => {
                let (d, at) = self
                    .cache
                    .get_or(
                        &format!("details {id} {max_samples}"),
                        Ttl::Forever,
                        self.client
                            .activity_details(id, DetailsOptions::samples_only(max_samples)),
                    )
                    .await?;
                let mut summary = json!({
                    "id": d.id(),
                    "samples": d.sample_count(),
                    "metrics": d.metric_keys(),
                });
                if !metrics.is_empty() {
                    let step = usize::try_from(every).unwrap_or(1).max(1);
                    let mut picked = serde_json::Map::new();
                    for key in &metrics {
                        let values = d.series(key).ok_or_else(|| {
                            CliError::invalid_input(
                                "--metrics",
                                format!(
                                    "the activity has no `{key}`; it has: {}",
                                    d.metric_keys().join(", ")
                                ),
                            )
                        })?;
                        picked.insert(
                            key.clone(),
                            values.into_iter().step_by(step).collect::<Vec<_>>().into(),
                        );
                    }
                    summary["series"] = Value::Object(picked);
                }
                self.out.item(shown(summary, &d)?, at)
            }
            ActivitiesCommand::Splits { id } => {
                let (s, at) = self
                    .cache
                    .get_or(
                        &format!("splits {id}"),
                        Ttl::Forever,
                        self.client.activity_splits(id),
                    )
                    .await?;
                let laps: Vec<Value> = s
                    .laps()
                    .map(|l| {
                        json!({
                            "lap": l.int("lapIndex"),
                            "distance_m": l.float("distance"),
                            "duration_s": l.float("duration"),
                            "avg_hr": l.float("averageHR"),
                        })
                    })
                    .collect();
                let summary = json!({ "id": s.id(), "laps": laps });
                self.out.item(shown(summary, &s)?, at)
            }
            ActivitiesCommand::Sets { id } => {
                let (s, at) = self
                    .cache
                    .get_or(
                        &format!("sets {id}"),
                        cache::HOUR,
                        self.client.exercise_sets(id),
                    )
                    .await?;
                let sets: Vec<Value> = s
                    .sets()
                    .map(|x| {
                        let exercise = x.exercise();
                        json!({
                            "type": x.set_type(),
                            "category": exercise.map(|e| e.0),
                            "exercise": exercise.and_then(|e| e.1),
                            "reps": x.repetitions(),
                            "weight_kg": x.weight().map(|g| g / 1000.0),
                            "duration_s": x.duration_seconds(),
                        })
                    })
                    .collect();
                let summary = json!({ "id": s.id(), "sets": sets });
                self.out.item(shown(summary, &s)?, at)
            }
            ActivitiesCommand::Fit { id, out } => {
                let bytes = self.client.original_file(id).await?;
                std::fs::write(&out, &bytes)
                    .map_err(|err| CliError::local("writing the FIT file", &err))?;
                self.out.object(&json!({
                    "saved": out.display().to_string(),
                    "bytes": bytes.len(),
                }));
                Ok(())
            }
            ActivitiesCommand::SetsSet { .. } => {
                Err(CliError::internal("a write reached the reader"))
            }
        }
    }

    async fn activity_list(
        &self,
        from: Option<String>,
        to: Option<String>,
        activity_type: Option<String>,
        paging: &Paging,
    ) -> Result<(), CliError> {
        let mut query = ActivityQuery::latest(paging.limit).skip(paging.page * paging.limit);
        if from.is_some() || to.is_some() {
            let to = to.unwrap_or_else(|| "today".to_owned());
            let range = match &from {
                Some(from) => dates::range(Some(from), &to)?,
                None => connectstack::DateRange::new(
                    "2000-01-01"
                        .parse()
                        .map_err(|_| CliError::internal("a date constant"))?,
                    dates::day(&to, "--to")?,
                )
                .map_err(|_| CliError::invalid_input("--to", "is before 2000"))?,
            };
            query = query.within(range);
        }
        if let Some(kind) = activity_type {
            query = query.of_type(kind);
        }
        let key = format!("activities {query:?}");
        let (list, at) = self
            .cache
            .get_or(&key, cache::MINUTES_5, self.client.activities(&query))
            .await?;
        let next = (list.len() == paging.limit as usize).then(|| paging.next_flags());
        let items = list
            .iter()
            .map(|a| {
                shown(
                    json!({
                        "id": a.id(),
                        "name": a.name(),
                        "type": a.type_key(),
                        "start": time(a.start()),
                        "start_local": text(a.start_local()),
                        "duration_s": a.duration_seconds(),
                        "distance_m": a.distance_meters(),
                        "avg_hr": a.average_heart_rate(),
                        "kcal": a.calories(),
                    }),
                    a,
                )
            })
            .collect::<Result<_, _>>()?;
        self.out.list(List { items, next }, at)
    }

    pub(crate) async fn workouts(&self, command: WorkoutsCommand) -> Result<(), CliError> {
        match command {
            WorkoutsCommand::List { paging } => {
                let start = paging.page * paging.limit;
                let (list, at) = self
                    .cache
                    .get_or(
                        &format!("workouts {start} {}", paging.limit),
                        cache::HOUR,
                        self.client.workouts(start, paging.limit),
                    )
                    .await?;
                let next = (list.len() == paging.limit as usize).then(|| paging.next_flags());
                let items = list
                    .iter()
                    .map(|w| {
                        shown(
                            json!({
                                "id": w.id(),
                                "name": w.name(),
                                "sport": w.sport(),
                                "updated": text(w.updated()),
                                "estimate_s": w.estimated_seconds(),
                            }),
                            w,
                        )
                    })
                    .collect::<Result<_, _>>()?;
                self.out.list(List { items, next }, at)
            }
            WorkoutsCommand::Get { id } => {
                let (w, at) = self
                    .cache
                    .get_or(
                        &format!("workout {id}"),
                        cache::HOUR,
                        self.client.workout(id),
                    )
                    .await?;
                let steps: Vec<Value> = w
                    .steps()
                    .map(|s| {
                        json!({
                            "order": s.int("stepOrder"),
                            "type": s.object("stepType").and_then(|t| t.text("stepTypeKey")),
                            "end": s.object("endCondition").and_then(|c| c.text("conditionTypeKey")),
                            "end_value": s.float("endConditionValue"),
                            "repeats": s.int("numberOfIterations"),
                            "steps": s.objects("workoutSteps").count(),
                        })
                    })
                    .collect();
                let summary = json!({
                    "id": w.id(),
                    "name": w.name(),
                    "sport": w.sport(),
                    "description": w.description(),
                    "steps": steps,
                });
                self.out.item(shown(summary, &w)?, at)
            }
            WorkoutsCommand::Scheduled { id } => {
                let entry = self.client.scheduled_workout(id).await?;
                let summary = json!({
                    "id": entry.id(),
                    "date": text(entry.date()),
                    "workout_id": entry.workout_id(),
                });
                self.out.item(shown(summary, &entry)?, None)
            }
            _ => Err(CliError::internal("a write reached the reader")),
        }
    }

    pub(crate) async fn exercises(&self, command: ExercisesCommand) -> Result<(), CliError> {
        let (catalog, at) = self
            .cache
            .get_or("exercises", cache::WEEK, self.client.exercises())
            .await?;
        let summary = |e: &Exercise| {
            json!({
                "category": e.category,
                "name": e.name,
                "display_name": e.display_name,
                "primary_muscles": e.primary_muscles,
            })
        };
        match command {
            ExercisesCommand::Search { term, paging } => {
                let found = catalog.search(&term);
                let start = (paging.page * paging.limit) as usize;
                let end = start.saturating_add(paging.limit as usize).min(found.len());
                let next = (end < found.len()).then(|| paging.next_flags());
                let items = found
                    .get(start.min(found.len())..end)
                    .unwrap_or_default()
                    .iter()
                    .map(|e| shown(summary(e), e))
                    .collect::<Result<_, _>>()?;
                self.out.list(List { items, next }, at)
            }
            ExercisesCommand::Check { category, name } => {
                if !catalog.contains(&category, name.as_deref()) {
                    return Err(CliError::new(
                        exit::NOT_FOUND,
                        "not_found",
                        "not in Garmin's exercise catalog",
                    )
                    .with("hint", "search with `connectstack exercises search WORDS`"));
                }
                if let Some(e) = name.and_then(|n| catalog.find(&category, &n)) {
                    return self.out.item(shown(summary(e), e)?, at);
                }
                self.out
                    .object(&json!({ "category": category, "found": true }));
                Ok(())
            }
        }
    }
}
