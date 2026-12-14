//! What `schema` says beyond the parser: what each write changes and how
//! to undo it, and each read's summary fields (ADR-0004 §3, §5, §7).

/// (command, what it changes, how to undo it).
pub(crate) const WRITES: &[(&str, &str, &str)] = &[
    (
        "training zones-set",
        "replaces every sport's heart-rate zones",
        "run `connectstack undo --from` on its output: puts the previous zones back",
    ),
    (
        "activities sets-set",
        "replaces every exercise set of one activity",
        "run `connectstack undo --from` on its output: puts the previous sets back",
    ),
    (
        "workouts create",
        "adds a workout to the library",
        "run `connectstack undo --from` on its output: deletes it",
    ),
    (
        "workouts delete",
        "deletes a workout from the library",
        "run `connectstack undo --from` on its output: creates it again, with a new id",
    ),
    (
        "workouts schedule",
        "adds a workout to the calendar",
        "run `connectstack undo --from` on its output: removes the entry",
    ),
    (
        "workouts unschedule",
        "removes a calendar entry (the workout stays)",
        "run `connectstack undo --from` on its output: schedules it again, as a new entry",
    ),
    (
        "workouts send",
        "queues a workout for a device's next sync; not verified",
        "none: the workout reaches the device at its next sync",
    ),
    (
        "undo",
        "reverses an earlier write",
        "the reversed write's own command, run again",
    ),
];

/// (command, its summary's fields). `--fields all` prints Garmin's object.
pub(crate) const SUMMARIES: &[(&str, &[&str])] = &[
    ("profile", &["display_name", "full_name"]),
    (
        "settings",
        &[
            "measurement_system",
            "first_day_of_week",
            "lactate_threshold_hr",
            "available_training_days",
        ],
    ),
    (
        "devices list",
        &["id", "name", "product", "status", "primary", "firmware"],
    ),
    ("devices settings", &["device_id", "field_count"]),
    ("devices last-used", &["device_id", "name", "last_upload"]),
    (
        "wellness summary",
        &[
            "date",
            "steps",
            "distance_m",
            "resting_hr",
            "min_hr",
            "max_hr",
            "stress_avg",
            "body_battery_low",
            "body_battery_high",
            "kcal_total",
            "kcal_active",
            "intensity_min_moderate",
            "intensity_min_vigorous",
            "sleep_s",
        ],
    ),
    (
        "wellness sleep",
        &[
            "date",
            "start",
            "end",
            "sleep_s",
            "deep_s",
            "light_s",
            "rem_s",
            "awake_s",
            "score",
            "resting_hr",
            "hrv_ms",
        ],
    ),
    (
        "wellness hrv",
        &[
            "date",
            "last_night_ms",
            "weekly_avg_ms",
            "status",
            "readings",
        ],
    ),
    (
        "wellness body-battery",
        &["date", "charged", "drained", "sample_count", "samples"],
    ),
    (
        "wellness stress",
        &["date", "avg", "max", "sample_count", "samples"],
    ),
    (
        "wellness heart-rate",
        &[
            "date",
            "resting",
            "resting_7d_avg",
            "min",
            "max",
            "sample_count",
            "samples",
        ],
    ),
    (
        "wellness weigh-ins",
        &["date", "at", "weight_kg", "bmi", "body_fat_pct", "source"],
    ),
    (
        "training readiness",
        &["date", "at", "score", "level", "recovery_min"],
    ),
    ("training status", &["date", "status", "devices"]),
    ("training vo2max", &["date", "vo2max", "vo2max_cycling"]),
    (
        "training zones",
        &["sport", "method", "floors", "max_hr", "resting_hr", "lthr"],
    ),
    (
        "activities list",
        &[
            "id",
            "name",
            "type",
            "start",
            "start_local",
            "duration_s",
            "distance_m",
            "avg_hr",
            "kcal",
        ],
    ),
    (
        "activities get",
        &[
            "id",
            "name",
            "type",
            "start",
            "start_local",
            "time_zone",
            "duration_s",
            "distance_m",
            "avg_hr",
            "kcal",
            "device_id",
        ],
    ),
    (
        "activities details",
        &["id", "samples", "metrics", "series"],
    ),
    ("activities splits", &["id", "laps"]),
    ("activities sets", &["id", "sets"]),
    (
        "workouts list",
        &["id", "name", "sport", "updated", "estimate_s"],
    ),
    (
        "workouts get",
        &["id", "name", "sport", "description", "steps"],
    ),
    ("workouts scheduled", &["id", "date", "workout_id"]),
    (
        "exercises search",
        &["category", "name", "display_name", "primary_muscles"],
    ),
];
