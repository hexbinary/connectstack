# ADR-0002 · How the library is organized, and its endpoints

**Status:** accepted (2026-12-14) · **Decides:** the library's module
layout, how responses are typed, which Garmin endpoints it covers and how,
how writes are made safe, and the order of work. The CLI is ADR-0003.
Follows spinstack ADR-0001 §7–§8 except where it says otherwise.

## Context

ADR-0001 built the login and session core and checked it live. What comes
next is the surface: everything fitcoach-v2's Garmin adapter relies on
(its `GarminAPI` protocol: 31 methods), plus searching Garmin's exercise
catalog. fitcoach stores Garmin's JSON raw and types it later; an agent
using the CLI wants small, predictable output; a future native application
wants types. One library has to serve all three.

Garmin's payloads are large and loosely specified: a day's sleep has
dozens of fields and several time series, an activity's details thousands
of samples described by a separate list of metric descriptors, the social
profile 64 fields. Garmin adds and renames fields without notice. Several
wellness endpoints put the account's **display name** in the URL path.

## Decisions

### 1. Modules by domain, methods on `Client`

As spinstack: one module per domain, each adding its methods to `Client`
in its own `impl Client` block, with its response types beside them.

```
src/
  lib.rs            re-exports; the crate's front page
  client/           (built) Client, builder, tokens, login, requests
  auth.rs, guard.rs, session.rs, store/, identity.rs, ...   (built)
  ids.rs            ActivityId, WorkoutId, DeviceId, ScheduleId
  date.rs           the calendar date type and date ranges
  unmodelled.rs     the fields a type does not model (names-only Debug)
  write.rs          Written<T>: what a write changed, and how to undo it
  profile.rs        social profile (display name, full name), user settings
  devices.rs        devices, one device's settings, the device last used
  wellness.rs       daily summary, sleep, HRV, body battery, stress,
                    heart rate, weigh-ins
  training.rs       training readiness, training status, max metrics
                    (VO2 max), heart-rate zones (read and replace)
  activities.rs     list, one activity, details, splits, exercise sets
                    (read and replace), the original FIT file
  workouts.rs       list, get, upload, delete, schedule, send to a device
  exercises.rs      Garmin's exercise catalog and its search
```

`client/` keeps the plumbing; no endpoint lives there. A domain module
never builds a URL by hand: it names a path and parameters, and
`client/request.rs` does the rest (pacing, token, retries, the API-host
check).

### 2. Typed views that keep everything, in Garmin's own names

Every read returns a type, and every type is a **lossless view** of
Garmin's JSON:

- Fields the library or its users rely on are typed: ids, dates, the
  handful of values each domain is about (a day's resting heart rate, an
  activity's start, type and duration, a workout's name and steps).
- Every other field is kept in `extra: Unmodelled`, which serializes back
  in place (`#[serde(flatten)]`). **Departure from spinstack**, which
  skips `extra` when serializing: fitcoach stores raw payloads and the CLI
  offers `--fields` over all of them, so nothing may be dropped.
- Field names stay Garmin's (`camelCase`), values stay in Garmin's units
  and formats (epoch milliseconds, local date-time strings, metres,
  seconds). A typed field is a checked accessor, not a conversion; helpers
  convert (`Activity::start()` gives a `Timestamp`).
- Typed fields are `Option` unless the library cannot work without them
  (ids), and types are `#[non_exhaustive]`, as spinstack ADR-0001 §8.
  Unmodelled field *names* are logged once per type at `debug`, never
  values.
- `Unmodelled`'s `Debug` prints names only: Garmin's payloads carry the
  account's name, location and GPS track.

So `serde_json::to_value(client.sleep(date).await?)` gives back what Garmin
sent (absent fields stay absent: `skip_serializing_if`), and fitcoach-style
raw storage needs no second method. `get_json` stays as the escape hatch
for endpoints the library does not cover.

Typing grows by need: a field gets a type when code uses it, not before.

### 3. Own data only: the display name is never a parameter

Endpoints that put a display name in the path get it from the account's
social profile, fetched once per client and cached (as
`garminconnect._require_display_name` does). No method takes a display
name, a user id or a profile id, so no method can read another member's
data. `get_json` cannot tell whose data a path reads, so its docs say own
data only, and the CLI (ADR-0003) does not expose it.

### 4. The endpoints

All under `https://connectapi.garmin.com`. Paths from `garminconnect`
0.3.16 (credited per ADR-0001 §11). `{dn}` is the cached display name.

| Method | HTTP | Path and parameters | Module |
|---|---|---|---|
| `social_profile()` | GET | `/userprofile-service/socialProfile` | profile |
| `user_settings()` | GET | `/userprofile-service/userprofile/user-settings` | profile |
| `devices()` | GET | `/device-service/deviceregistration/devices` | devices |
| `device_settings(id)` | GET | `/device-service/deviceservice/device-info/settings/{id}` | devices |
| `device_last_used()` | GET | `/device-service/deviceservice/mylastused` | devices |
| `daily_summary(date)` | GET | `/usersummary-service/usersummary/daily/{dn}?calendarDate=` | wellness |
| `sleep(date)` | GET | `/wellness-service/wellness/dailySleepData/{dn}?date=&nonSleepBufferMinutes=60` | wellness |
| `hrv(date)` | GET | `/hrv-service/hrv/{date}` (204 on days without) | wellness |
| `body_battery(range)` | GET | `/wellness-service/wellness/bodyBattery/reports/daily?startDate=&endDate=` | wellness |
| `stress(date)` | GET | `/wellness-service/wellness/dailyStress/{date}` | wellness |
| `heart_rates(date)` | GET | `/wellness-service/wellness/dailyHeartRate/{dn}?date=` | wellness |
| `weigh_ins(range)` | GET | `/weight-service/weight/range/{start}/{end}?includeAll=true` | wellness |
| `training_readiness(date)` | GET | `/metrics-service/metrics/trainingreadiness/{date}` | training |
| `training_status(date)` | GET | `/metrics-service/metrics/trainingstatus/aggregated/{date}` | training |
| `max_metrics(range)` | GET | `/metrics-service/metrics/maxmet/daily/{start}/{end}` | training |
| `hr_zones()` | GET | `/biometric-service/heartRateZones` | training |
| `set_hr_zones(zones)` | PUT | same; replaces every sport's zones | training |
| `activities(query)` | GET | `/activitylist-service/activities/search/activities?start=&limit=&startDate=&endDate=&activityType=` | activities |
| `activity(id)` | GET | `/activity-service/activity/{id}` | activities |
| `activity_details(id, opts)` | GET | `/activity-service/activity/{id}/details?maxChartSize=&maxPolylineSize=` | activities |
| `activity_splits(id)` | GET | `/activity-service/activity/{id}/splits` | activities |
| `exercise_sets(id)` | GET | `/activity-service/activity/{id}/exerciseSets` | activities |
| `set_exercise_sets(id, sets)` | PUT | same; replaces all sets | activities |
| `original_file(id)` | GET | `/download-service/files/activity/{id}` (a zip holding the FIT file) | activities |
| `workouts(start, limit)` | GET | `/workout-service/workouts?start=&limit=` | workouts |
| `workout(id)` | GET | `/workout-service/workout/{id}` | workouts |
| `create_workout(workout)` | POST | `/workout-service/workout` | workouts |
| `delete_workout(id)` | DELETE | `/workout-service/workout/{id}` | workouts |
| `schedule_workout(id, date)` | POST | `/workout-service/schedule/{id}` `{"date": …}` | workouts |
| `send_workout_to_device(id, device)` | POST | `/device-service/devicemessage/messages` | workouts |
| `exercises()`, `Exercises::search(term)` | — | §7 | exercises |

fitcoach's `profile_name` is `social_profile().full_name`; its
`token_json` has no counterpart (the session store replaces it).

- **Lists** say whether more exists. `activities` takes a query (date
  range, type, page) and returns one page; `activities_between(range)`
  walks pages, stopping at an empty page or a cap (100 pages), never
  looping without end.
- **Dates** are `jiff::civil::Date` (already a dependency; no new crate).
  A range is checked (`start <= end`) when built.
- **Ids** are `u64` newtypes, so an activity id cannot be passed as a
  workout id.
- **Empty days:** a 204 or `null` answer is `Ok(None)` where Garmin uses
  it for "no data that day", not an error.

### 5. Activity details: samples by name

`activity_details` returns Garmin's payload losslessly, plus
`ActivityDetails::series()`: the per-sample arrays paired with their
`metricDescriptors`, so a caller asks for `"directHeartRate"` by name
instead of by position. Sample count follows `maxChartSize` (default
2,000, as Garmin's web app; fitcoach asks for 20,000).

### 6. Writes: verified, reported, undoable

As spinstack ADR-0001 §7 and ADR-0003 §7, adapted:

- Every write reads the state before it, performs the write, reads it
  back, and compares; a mismatch is `Error::NotReflected { expected,
  found }`. Garmin's success answer is not evidence.
- Every write returns `Written<T>`: `before`, `after`, and `undo`, a
  description of the write that reverses it (the sets or zones replaced;
  the workout to delete; the schedule entry to remove).
- How each is verified:

| Write | Read back |
|---|---|
| `set_exercise_sets` | `exercise_sets(id)`: same sets, same order |
| `set_hr_zones` | `hr_zones()`: same zones |
| `create_workout` | `workout(new id)`: same name and steps |
| `delete_workout` | `workout(id)` is `NotFound` |
| `schedule_workout` | the answer's schedule id, then the calendar entry; the exact read is found in the live writes check |
| `send_workout_to_device` | the device's message queue, if Garmin offers a read; otherwise reported as `verified: false`, never as success |

- Writes are never retried after a 429 or a timeout: a write that may
  have landed is read back, not repeated.
- A live writes example (`examples/writes.rs`) performs each write on the
  owner's account and undoes it, with their go-ahead each time, printing
  shapes only.

### 7. The exercise catalog: Garmin's own, fetched, not copied

`garminconnect` ships a generated copy (1,527 exercises in 47
categories), built from the catalog Garmin's web workout editor loads.
connectstack does not copy it. `client.exercises()` fetches that catalog
from Garmin (one request; no login needed) and returns an `Exercises`
value with `search(term)` and `contains(category, name)`; the CLI caches
it (ADR-0003). Which URL serves it is confirmed in the shapes run (§9)
before the code is written; if Garmin offers no such file, this section
is revisited.

### 8. The FIT file: unzipped by the library

Garmin's original-file download is a zip holding one FIT file.
`original_file(id)` returns the FIT bytes, read from the zip by a small
reader of our own (one entry, stored or deflated, CRC checked), with
`miniz_oxide` for the deflate step behind a default-off feature
`fit-unzip` (+2 crates, pure Rust: `miniz_oxide`, `adler2`). Without the
feature, `original_zip(id)` returns the archive as it came. Parsing FIT is
out of scope.

### 9. Fixtures: synthetic, shaped from real ones

Tests replay synthetic JSON through the mock server, one fixture per
endpoint and case (a full day, an empty day, a 204). Their **shapes**
(field names and JSON types, never values) come from:

- fitcoach-v2's reduced fixtures, read locally by a script that prints
  structure only;
- `examples/shapes.rs`, a read-only live example the owner runs: one
  request per read endpoint for one date, printing each answer's field
  names and types. No login (the saved session is used), no values.

Values are invented. No captured payload is committed.

### 10. Order of work

1. Foundations: ids, dates, `Unmodelled`, the display-name cache, PUT /
   POST / DELETE / bytes in `client/request.rs`, `Written<T>`.
2. `examples/shapes.rs`; the owner runs it once.
3. Reads, domain by domain, each with fixtures and tests: profile,
   devices, wellness, training, activities, workouts.
4. Writes with read-back; `examples/writes.rs`, run once by the owner.
5. The exercise catalog and the FIT download.
6. ADR-0003 (the CLI), then the CLI.

## Consequences

- No new required dependency; `fit-unzip` adds two optional crates.
- `Error` gains `NotReflected { expected, found }`.
- The crate's public surface grows by about thirty methods; each has a
  doc comment with an example, a fixture-backed test, and its `Error`
  cases.
- Garmin renaming a field the library types becomes `Error::Decode` for
  a required field, or a `None` for an optional one; a field it does not
  type cannot break it.

## Resolved in review (2026-12-14)

a. Typing: typed views that keep every field and serialize losslessly (§2).
b. FIT: unzipped in the library behind the optional `fit-unzip` feature
   (§8).
c. Exercise catalog: fetched from Garmin at run time and cached by the
   CLI; no copy in the repository (§7).
d. Order of work as in §10, the shapes run before the reads.
