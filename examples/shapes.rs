//! Prints the **shape** of every read endpoint's answer (ADR-0002 §9), so
//! synthetic fixtures can match Garmin's real structure. **Read-only; run
//! only by the account's owner, in their own terminal.** Never in CI.
//!
//! Uses the session `examples/probe.rs` saved; it has no password, so it
//! never logs in. About 25 GET requests, paced 500 ms apart.
//!
//! ```sh
//! export CONNECTSTACK_IDENTITY=~/.config/connectstack/identity.json
//! export CONNECTSTACK_SESSION=~/.config/connectstack/session.json
//! cargo run --example shapes              # yesterday (UTC)
//! cargo run --example shapes 2026-12-10   # a day with an activity
//! ```
//!
//! Writes `target/shapes/<date>.txt` and prints one line per endpoint.
//! What is written: field names, JSON types, list lengths, and for strings
//! only what they look like (`date`, `datetime`, `text`). Never a value.
//! Objects whose keys are themselves data (dates, ids) are shown as a map
//! without their keys.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use connectstack::store::FileStore;
use connectstack::{AppIdentity, Client, Date};
use serde_json::Value;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("stopped: {err}");
            ExitCode::FAILURE
        }
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "a linear script: one request per endpoint, in the ADR's order"
)]
async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let identity = AppIdentity::from_json(&std::fs::read(env_path("CONNECTSTACK_IDENTITY")?)?)?;
    let client = Client::builder(identity)
        .token_store(FileStore::new(env_path("CONNECTSTACK_SESSION")?))
        .build()?;
    let date: Date = match std::env::args().nth(1) {
        Some(arg) => arg.parse()?,
        None => jiff::tz::Offset::UTC
            .to_datetime(connectstack::Timestamp::now())
            .date()
            .yesterday()?,
    };
    let month_ago = date.checked_sub(jiff::Span::new().days(30))?;
    let (d, m) = (date.to_string(), month_ago.to_string());

    let mut report = String::new();
    let mut shapes = Shapes::new(&client, &mut report);

    let profile = shapes
        .get("social profile", "/userprofile-service/socialProfile", &[])
        .await;
    let Some(dn) = profile
        .as_ref()
        .and_then(|p| p["displayName"].as_str())
        .map(encode)
    else {
        return Err("no display name: is the session logged in? (run the probe)".into());
    };
    shapes
        .get(
            "user settings",
            "/userprofile-service/userprofile/user-settings",
            &[],
        )
        .await;

    let devices = shapes
        .get("devices", "/device-service/deviceregistration/devices", &[])
        .await;
    shapes
        .get(
            "device last used",
            "/device-service/deviceservice/mylastused",
            &[],
        )
        .await;
    if let Some(id) = first_id(devices.as_ref(), "deviceId") {
        let path = format!("/device-service/deviceservice/device-info/settings/{id}");
        shapes.get("device settings", &path, &[]).await;
    }

    let summary = format!("/usersummary-service/usersummary/daily/{dn}");
    shapes
        .get("daily summary", &summary, &[("calendarDate", &d)])
        .await;
    let sleep = format!("/wellness-service/wellness/dailySleepData/{dn}");
    shapes
        .get(
            "sleep",
            &sleep,
            &[("date", &d), ("nonSleepBufferMinutes", "60")],
        )
        .await;
    shapes
        .get("hrv", &format!("/hrv-service/hrv/{d}"), &[])
        .await;
    shapes
        .get(
            "body battery",
            "/wellness-service/wellness/bodyBattery/reports/daily",
            &[("startDate", &d), ("endDate", &d)],
        )
        .await;
    shapes
        .get(
            "stress",
            &format!("/wellness-service/wellness/dailyStress/{d}"),
            &[],
        )
        .await;
    let hr = format!("/wellness-service/wellness/dailyHeartRate/{dn}");
    shapes.get("heart rates", &hr, &[("date", &d)]).await;
    let weigh = format!("/weight-service/weight/range/{m}/{d}");
    shapes
        .get("weigh-ins (30 days)", &weigh, &[("includeAll", "true")])
        .await;

    let readiness = format!("/metrics-service/metrics/trainingreadiness/{d}");
    shapes.get("training readiness", &readiness, &[]).await;
    let status = format!("/metrics-service/metrics/trainingstatus/aggregated/{d}");
    shapes.get("training status", &status, &[]).await;
    shapes
        .get(
            "max metrics",
            &format!("/metrics-service/metrics/maxmet/daily/{d}/{d}"),
            &[],
        )
        .await;
    shapes
        .get("hr zones", "/biometric-service/heartRateZones", &[])
        .await;

    let activities = shapes
        .get(
            "activities (30 days, up to 20)",
            "/activitylist-service/activities/search/activities",
            &[
                ("startDate", &m),
                ("endDate", &d),
                ("start", "0"),
                ("limit", "20"),
            ],
        )
        .await;
    let list = activities
        .as_ref()
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let strength = list
        .iter()
        .find(|a| a["activityType"]["typeKey"].as_str() == Some("strength_training"));
    if let Some(id) = list.first().and_then(|a| id_of(&a["activityId"])) {
        let base = format!("/activity-service/activity/{id}");
        shapes.get("activity", &base, &[]).await;
        let details = format!("{base}/details");
        shapes
            .get(
                "activity details (10 samples)",
                &details,
                &[("maxChartSize", "10"), ("maxPolylineSize", "0")],
            )
            .await;
        shapes
            .get("activity splits", &format!("{base}/splits"), &[])
            .await;
        if let Ok(id) = id.parse() {
            shapes.file("original file", id).await;
        }
    } else {
        shapes.note(
            "activity, details, splits, original file",
            "skipped: no activity in the 30 days",
        );
    }
    match strength.and_then(|a| id_of(&a["activityId"])) {
        Some(id) => {
            let path = format!("/activity-service/activity/{id}/exerciseSets");
            shapes
                .get("exercise sets (a strength activity)", &path, &[])
                .await;
        }
        None => shapes.note(
            "exercise sets",
            "skipped: no strength activity in the 30 days",
        ),
    }

    let workouts = shapes
        .get(
            "workouts (up to 5)",
            "/workout-service/workouts",
            &[("start", "0"), ("limit", "5")],
        )
        .await;
    if let Some(id) = first_id(workouts.as_ref(), "workoutId") {
        shapes
            .get("workout", &format!("/workout-service/workout/{id}"), &[])
            .await;
    }

    shapes.catalog().await;

    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/shapes");
    std::fs::create_dir_all(&dir)?;
    let out = dir.join(format!("{d}.txt"));
    std::fs::write(&out, report)?;
    println!(
        "\nshapes written to {} ({} API requests)",
        out.display(),
        client.requests_made()
    );
    Ok(())
}

/// Runs each request, prints one line, and appends its shape to the report.
struct Shapes<'a> {
    client: &'a Client,
    report: &'a mut String,
}

impl<'a> Shapes<'a> {
    fn new(client: &'a Client, report: &'a mut String) -> Self {
        Self { client, report }
    }

    async fn get(&mut self, name: &str, path: &str, query: &[(&str, &str)]) -> Option<Value> {
        match self.client.get_json(path, query).await {
            Ok(value) => {
                println!("{name}: {}", summary(&value));
                let _ = writeln!(self.report, "## {name}\n{}", render(&shape(&value), 0));
                Some(value)
            }
            Err(err) => {
                println!("{name}: error: {err}");
                let _ = writeln!(self.report, "## {name}\nerror: {err}\n");
                None
            }
        }
    }

    fn note(&mut self, name: &str, note: &str) {
        println!("{name}: {note}");
        let _ = writeln!(self.report, "## {name}\n{note}\n");
    }

    /// The original-file download: its size and zip layout, no contents.
    async fn file(&mut self, name: &str, id: connectstack::ids::ActivityId) {
        let result = self.client.original_zip(id).await;
        let line = match result {
            Ok(bytes) => describe_zip(&bytes),
            Err(err) => format!("error: {err}"),
        };
        println!("{name}: {line}");
        let _ = writeln!(self.report, "## {name}\n{line}\n");
    }

    /// Candidate locations of Garmin's public exercise catalog (ADR-0002
    /// §7): status and shape. No login, no account data.
    async fn catalog(&mut self) {
        let http = reqwest::Client::new();
        for url in [
            "https://connect.garmin.com/web-data/exercises/Exercises.json",
            "https://connect.garmin.com/web-translations/exercise_types/exercise_types.properties",
        ] {
            let line = match http.get(url).send().await {
                Ok(response) => {
                    let status = response.status().as_u16();
                    let kind = response
                        .headers()
                        .get("content-type")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("?")
                        .to_owned();
                    let body = response.bytes().await.unwrap_or_default();
                    let parsed = serde_json::from_slice::<Value>(&body).ok();
                    let detail = parsed
                        .as_ref()
                        .map_or_else(|| format!("{} bytes, not JSON", body.len()), summary);
                    if let Some(value) = &parsed {
                        let _ = writeln!(
                            self.report,
                            "## catalog {url}\n{}",
                            render(&shape(value), 0)
                        );
                    } else {
                        let lines = body.split(|b| *b == b'\n').count();
                        let _ =
                            writeln!(self.report, "## catalog {url}\nnot JSON, {lines} lines\n");
                    }
                    format!("HTTP {status}, {kind}, {detail}")
                }
                Err(err) => format!("error: {err}"),
            };
            println!("catalog {url}: {line}");
        }
    }
}

/// One line about a value: its kind and size.
fn summary(value: &Value) -> String {
    match value {
        Value::Null => "empty (null or 204)".to_owned(),
        Value::Array(items) => format!("list of {}", items.len()),
        Value::Object(fields) => format!("object with {} fields", fields.len()),
        _ => "a single value".to_owned(),
    }
}

/// The shape of a JSON value: types, field names, list lengths.
#[derive(Clone, PartialEq)]
enum Shape {
    Null,
    Bool,
    Int,
    Float,
    Str(&'static str),
    List {
        min: usize,
        max: usize,
        item: Box<Shape>,
    },
    Object(BTreeMap<String, (Shape, bool)>),
    /// Keys are data (dates, ids); only how many and what they map to.
    Map {
        keys: &'static str,
        len: usize,
        value: Box<Shape>,
    },
    Union(Vec<Shape>),
    Nothing,
}

fn shape(value: &Value) -> Shape {
    match value {
        Value::Null => Shape::Null,
        Value::Bool(_) => Shape::Bool,
        Value::Number(n) if n.is_f64() => Shape::Float,
        Value::Number(_) => Shape::Int,
        Value::String(s) => Shape::Str(string_kind(s)),
        Value::Array(items) => Shape::List {
            min: items.len(),
            max: items.len(),
            item: Box::new(items.iter().map(shape).fold(Shape::Nothing, merge)),
        },
        Value::Object(fields) => {
            if !fields.is_empty() && fields.keys().all(|k| key_is_data(k)) {
                return Shape::Map {
                    keys: string_kind(fields.keys().next().map_or("", String::as_str)),
                    len: fields.len(),
                    value: Box::new(fields.values().map(shape).fold(Shape::Nothing, merge)),
                };
            }
            Shape::Object(
                fields
                    .iter()
                    .map(|(k, v)| (k.clone(), (shape(v), true)))
                    .collect(),
            )
        }
    }
}

/// What a string looks like, never what it says.
fn string_kind(s: &str) -> &'static str {
    let b = s.as_bytes();
    let digits =
        |r: std::ops::Range<usize>| b.get(r).is_some_and(|x| x.iter().all(u8::is_ascii_digit));
    let date = b.len() >= 10
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10);
    if date && b.len() == 10 {
        "date"
    } else if date && matches!(b.get(10), Some(b'T' | b' ')) {
        "datetime"
    } else if !s.is_empty() && s.bytes().all(|x| x.is_ascii_digit()) {
        "digits"
    } else if s.is_empty() {
        "empty"
    } else {
        "text"
    }
}

/// Keys that are data rather than field names: dates and numbers.
fn key_is_data(key: &str) -> bool {
    matches!(string_kind(key), "date" | "datetime" | "digits")
}

fn merge(a: Shape, b: Shape) -> Shape {
    match (a, b) {
        (Shape::Nothing, x) | (x, Shape::Nothing) => x,
        (Shape::Int, Shape::Float) | (Shape::Float, Shape::Int) => Shape::Float,
        (
            Shape::List {
                min: a1,
                max: a2,
                item: ai,
            },
            Shape::List {
                min: b1,
                max: b2,
                item: bi,
            },
        ) => Shape::List {
            min: a1.min(b1),
            max: a2.max(b2),
            item: Box::new(merge(*ai, *bi)),
        },
        (
            Shape::Map {
                keys,
                len: a,
                value: av,
            },
            Shape::Map {
                len: b, value: bv, ..
            },
        ) => Shape::Map {
            keys,
            len: a.max(b),
            value: Box::new(merge(*av, *bv)),
        },
        (Shape::Object(mut a), Shape::Object(b)) => {
            for (_, (_, always)) in a.iter_mut().filter(|(k, _)| !b.contains_key(*k)) {
                *always = false;
            }
            for (k, (shape, always)) in b {
                match a.remove(&k) {
                    Some((existing, was)) => {
                        a.insert(k, (merge(existing, shape), was && always));
                    }
                    None => {
                        a.insert(k, (shape, false));
                    }
                }
            }
            Shape::Object(a)
        }
        (x, y) if x == y => x,
        (Shape::Union(mut items), y) => {
            if !items.contains(&y) {
                items.push(y);
            }
            Shape::Union(items)
        }
        (x, y) => Shape::Union(vec![x, y]),
    }
}

fn render(shape: &Shape, indent: usize) -> String {
    let pad = "  ".repeat(indent);
    match shape {
        Shape::Object(fields) if fields.is_empty() => "{}\n".to_owned(),
        Shape::Object(fields) => {
            let mut out = String::from("\n");
            for (name, (field, always)) in fields {
                let mark = if *always { "" } else { "?" };
                let _ = write!(out, "{pad}  {name}{mark}: {}", render(field, indent + 1));
            }
            out
        }
        Shape::List { min, max, item } => {
            let len = if min == max {
                format!("{min}")
            } else {
                format!("{min}..{max}")
            };
            format!("list[{len}] of {}", render(item, indent))
        }
        Shape::Map { keys, len, value } => {
            format!("map of {len} ({keys} keys) to {}", render(value, indent))
        }
        Shape::Union(items) => {
            let simple: Vec<String> = items
                .iter()
                .map(|s| render(s, indent).trim_end().to_owned())
                .collect();
            format!("{}\n", simple.join(" | "))
        }
        Shape::Null => "null\n".to_owned(),
        Shape::Bool => "bool\n".to_owned(),
        Shape::Int => "int\n".to_owned(),
        Shape::Float => "float\n".to_owned(),
        Shape::Str(kind) => format!("string({kind})\n"),
        Shape::Nothing => "nothing\n".to_owned(),
    }
}

/// A zip's layout from its first local header: no names, no contents.
fn describe_zip(bytes: &[u8]) -> String {
    if bytes.get(0..4) != Some(b"PK\x03\x04") {
        return format!("{} bytes, not a zip", bytes.len());
    }
    let u16_at = |i: usize| {
        bytes
            .get(i..i + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let method = match u16_at(8) {
        Some(0) => "stored".to_owned(),
        Some(8) => "deflated".to_owned(),
        Some(other) => format!("method {other}"),
        None => "?".to_owned(),
    };
    let flags = u16_at(6).unwrap_or(0);
    let entries = bytes.windows(4).filter(|w| *w == b"PK\x01\x02").count();
    format!(
        "zip, {} bytes, {entries} entr{}, first entry {method}, data descriptor: {}",
        bytes.len(),
        if entries == 1 { "y" } else { "ies" },
        flags & 0x8 != 0
    )
}

fn first_id(list: Option<&Value>, field: &str) -> Option<String> {
    list?
        .as_array()?
        .first()
        .and_then(|item| id_of(&item[field]))
}

fn id_of(value: &Value) -> Option<String> {
    match value {
        Value::Number(n) => n.as_u64().map(|n| n.to_string()),
        Value::String(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => {
            Some(s.clone())
        }
        _ => None,
    }
}

/// Percent-encodes a path segment.
fn encode(segment: &str) -> String {
    segment
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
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
