# ADR-0003 · Typed views are accessors over the JSON as it came

**Status:** accepted (2026-12-14) · **Decides:** how ADR-0002 §2's
lossless typed views are built. Refines ADR-0002 §2 (the mechanism only;
its goals stand). The CLI's ADR becomes ADR-0004.

## Context

ADR-0002 §2 planned typed struct fields for what the library relies on,
with every other field kept in a flattened `extra` map. The shapes survey
(2026-12-14) showed two ways that breaks the ADR's own goals:

- **Not lossless.** A typed field is re-serialized in Rust's form, not
  Garmin's: a number read into `f64` comes back as `65.0` where Garmin
  sent `65`; a field absent and a field `null` both come back one way.
- **Not robust.** Garmin sends the same field as an integer one day and a
  float another (`boneMass`, `floorsAscended`, `height`). A strictly typed
  optional field turns that into a decode error for the whole response,
  which ADR-0002 §2 promised a field outside the library's needs could
  never cause.

## Decision

Each response type **holds Garmin's JSON object exactly as it came** and
offers **typed accessor methods** over it.

- `Object` is a JSON object kept as received (`#[serde(transparent)]`,
  `Debug` shows field names only). `Fields<'a>` is a borrowed view of one,
  with checked accessors: `int`, `float`, `text`, `bool`, `date`,
  `timestamp_ms` (epoch milliseconds), `gmt` (Garmin's GMT date-time
  strings), `local` (local date-time strings), `object`, `objects`.
  Each returns `None` when the field is absent, `null` or of another
  kind; `int` accepts a float with no fraction, `float` any number.
- Domain types are newtypes over `Object` (`Sleep`, `Activity`, ...) with
  methods named for what they mean (`Sleep::deep_sleep_seconds()`), and
  `fields()` for everything else.
- **Required fields are checked once, when decoding:** an id the library
  needs (an activity's `activityId`) must be present and valid, or the
  response is `Error::Decode` naming the field. Their accessors then
  return the value, not an `Option`.
- Serializing a type writes back the object it holds, byte for byte the
  same values.

## Consequences

- Lossless by construction; a surprising value in a field yields `None`
  from its accessor, never a failed request.
- Typed access is a method call (`activity.start_gmt()`) rather than a
  field (`activity.start_gmt`). Pattern matching on response structs is
  not possible; nothing needed it.
- `Unmodelled` and the unmodelled-names logging go: every field is
  "unmodelled" in the old sense. `Object`'s `Debug` keeps the names-only
  rule.
- Accessors that compute (time series from parallel arrays, an
  activity's samples by metric name) sit beside the simple ones.
