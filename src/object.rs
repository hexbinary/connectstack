//! Garmin's JSON objects, kept as they came, with typed accessors
//! (ADR-0003).
//!
//! Every response type holds an [`Object`]: the JSON object exactly as
//! Garmin sent it. Typed values come from accessor methods on a
//! [`Fields`] view, which answer `None` when a field is absent, `null` or
//! not of the kind asked for. Nothing is converted on the way in, so
//! serializing a response gives back what Garmin sent.

use std::fmt;

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::Offset;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A JSON object, kept exactly as Garmin sent it.
///
/// Its `Debug` output lists field **names** only: Garmin's answers carry
/// the account's name, location and GPS tracks, and `Debug` output ends up
/// in logs.
#[derive(Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct Object(Map<String, Value>);

impl Object {
    /// A typed view of the fields.
    #[must_use]
    pub fn fields(&self) -> Fields<'_> {
        Fields(&self.0)
    }

    /// The fields as a JSON map.
    #[must_use]
    pub fn as_map(&self) -> &Map<String, Value> {
        &self.0
    }

    /// The fields as an owned JSON map.
    #[must_use]
    pub fn into_map(self) -> Map<String, Value> {
        self.0
    }
}

impl From<Map<String, Value>> for Object {
    fn from(map: Map<String, Value>) -> Self {
        Self(map)
    }
}

impl fmt::Debug for Object {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

/// A borrowed view of a JSON object's fields, with checked accessors.
///
/// Each accessor returns `None` when the field is absent, `null`, or not
/// the kind asked for: a surprising value never fails a request.
#[derive(Clone, Copy)]
pub struct Fields<'a>(&'a Map<String, Value>);

impl fmt::Debug for Fields<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl<'a> Fields<'a> {
    /// A view of `map`.
    pub(crate) fn from_map(map: &'a Map<String, Value>) -> Self {
        Self(map)
    }

    /// The field's JSON value.
    #[must_use]
    pub fn get(self, name: &str) -> Option<&'a Value> {
        self.0.get(name).filter(|v| !v.is_null())
    }

    /// The fields as a JSON map, as Garmin sent them.
    #[must_use]
    pub fn as_map(self) -> &'a Map<String, Value> {
        self.0
    }

    /// The field names.
    pub fn names(self) -> impl Iterator<Item = &'a str> {
        self.0.keys().map(String::as_str)
    }

    /// An integer. A float with no fractional part counts: Garmin sends
    /// some integers as `65.0`.
    #[must_use]
    pub fn int(self, name: &str) -> Option<i64> {
        as_int(self.get(name)?)
    }

    /// Any number, as a float.
    #[must_use]
    pub fn float(self, name: &str) -> Option<f64> {
        self.get(name)?.as_f64()
    }

    /// A string.
    #[must_use]
    pub fn text(self, name: &str) -> Option<&'a str> {
        self.get(name)?.as_str()
    }

    /// A boolean.
    #[must_use]
    pub fn bool(self, name: &str) -> Option<bool> {
        self.get(name)?.as_bool()
    }

    /// A calendar date: `"2026-01-15"`, or the date part of a date-time
    /// string.
    #[must_use]
    pub fn date(self, name: &str) -> Option<Date> {
        self.text(name)?.get(..10)?.parse().ok()
    }

    /// An instant given as milliseconds since the Unix epoch.
    #[must_use]
    pub fn timestamp_ms(self, name: &str) -> Option<Timestamp> {
        Timestamp::from_millisecond(self.int(name)?).ok()
    }

    /// An instant given as a GMT date-time string, as Garmin writes them
    /// (`"2026-01-15T08:00:00.0"`, `"2026-01-15 08:00:00"`).
    #[must_use]
    pub fn gmt(self, name: &str) -> Option<Timestamp> {
        Offset::UTC.to_timestamp(self.local(name)?).ok()
    }

    /// A local date-time string, with no time zone.
    #[must_use]
    pub fn local(self, name: &str) -> Option<DateTime> {
        parse_datetime(self.text(name)?)
    }

    /// A nested object.
    #[must_use]
    pub fn object(self, name: &str) -> Option<Fields<'a>> {
        self.get(name)?.as_object().map(Fields)
    }

    /// The objects in a list field; anything in it that is not an object is
    /// skipped. Empty when the field is absent.
    pub fn objects(self, name: &str) -> impl Iterator<Item = Fields<'a>> {
        self.get(name)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_object().map(Fields))
    }

    /// The field decoded as `T`, e.g. an id type.
    #[must_use]
    pub fn parse<T: DeserializeOwned>(self, name: &str) -> Option<T> {
        T::deserialize(self.get(name)?).ok()
    }
}

/// An integer, or a float with no fractional part.
pub(crate) fn as_int(value: &Value) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return Some(n);
    }
    let f = value.as_f64()?;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "checked: integral and within i64's range"
    )]
    let fits = f.fract() == 0.0 && f >= i64::MIN as f64 && f < i64::MAX as f64;
    #[allow(clippy::cast_possible_truncation, reason = "checked above")]
    fits.then_some(f as i64)
}

/// A date-time in Garmin's forms: `T` or a space between date and time,
/// optional fraction, optional trailing `Z`.
fn parse_datetime(text: &str) -> Option<DateTime> {
    let text = text.strip_suffix('Z').unwrap_or(text);
    if text.len() > 10 && text.as_bytes()[10] == b' ' {
        let mut owned = text.to_owned();
        owned.replace_range(10..11, "T");
        return owned.parse().ok();
    }
    text.parse().ok()
}

/// Defines a response type: a newtype over [`Object`], serialized as the
/// object it holds, with `fields()` and `into_object()`. With
/// `id: Type = "field"`, that field must hold a valid id when decoding,
/// and `id()` returns it.
macro_rules! record {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, PartialEq, serde::Deserialize, serde::Serialize)]
        #[serde(transparent)]
        pub struct $name($crate::object::Object);

        impl $name {
            /// Every field, as Garmin sent it.
            #[must_use]
            pub fn fields(&self) -> $crate::object::Fields<'_> {
                self.0.fields()
            }

            /// The JSON object as Garmin sent it.
            #[must_use]
            pub fn into_object(self) -> $crate::object::Object {
                self.0
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_tuple(stringify!($name)).field(&self.0).finish()
            }
        }
    };
    ($(#[$doc:meta])* $name:ident, id: $id:ty = $field:literal) => {
        $(#[$doc])*
        #[derive(Clone, PartialEq, serde::Deserialize, serde::Serialize)]
        #[serde(try_from = "crate::object::Object", into = "crate::object::Object")]
        pub struct $name {
            id: $id,
            object: $crate::object::Object,
        }

        impl $name {
            #[doc = concat!("The `", $field, "` field.")]
            #[must_use]
            pub fn id(&self) -> $id {
                self.id
            }

            /// Every field, as Garmin sent it.
            #[must_use]
            pub fn fields(&self) -> $crate::object::Fields<'_> {
                self.object.fields()
            }

            /// The JSON object as Garmin sent it.
            #[must_use]
            pub fn into_object(self) -> $crate::object::Object {
                self.object
            }
        }

        impl TryFrom<$crate::object::Object> for $name {
            type Error = String;

            fn try_from(object: $crate::object::Object) -> Result<Self, String> {
                // Worded as serde words a missing field, so the decode
                // error names it (`decode::error_path`).
                let id = object
                    .fields()
                    .parse::<$id>($field)
                    .ok_or_else(|| concat!("missing field `", $field, "`").to_owned())?;
                Ok(Self { id, object })
            }
        }

        impl From<$name> for $crate::object::Object {
            fn from(value: $name) -> Self {
                value.object
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($name))
                    .field("id", &self.id)
                    .field("fields", &self.object)
                    .finish()
            }
        }
    };
}
pub(crate) use record;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn object(value: Value) -> Object {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn accessors_check_kinds_and_never_fail() {
        let o = object(json!({
            "steps": 1200, "floors": 3.0, "bone": 2.5, "name": "x", "on": true,
            "nothing": null, "date": "2026-01-15", "gmt": "2026-01-15T08:00:00.0",
            "spaced": "2026-01-15 08:00:00", "zulu": "2026-01-15T08:00:00Z",
            "ms": 1_768_464_000_000_i64, "nested": {"a": 1}, "list": [{"b": 2}, 3, {"b": 4}]
        }));
        let f = o.fields();
        assert_eq!(f.int("steps"), Some(1200));
        assert_eq!(f.int("floors"), Some(3));
        assert_eq!(f.int("bone"), None);
        assert_eq!(f.float("steps"), Some(1200.0));
        assert_eq!(f.text("steps"), None);
        assert_eq!(f.text("name"), Some("x"));
        assert_eq!(f.bool("on"), Some(true));
        assert_eq!(f.get("nothing"), None);
        assert_eq!(f.int("absent"), None);
        assert_eq!(f.date("date").unwrap().to_string(), "2026-01-15");
        assert_eq!(f.date("gmt").unwrap().to_string(), "2026-01-15");
        let at = f.gmt("gmt").unwrap();
        assert_eq!(at.as_second(), 1_768_464_000);
        assert_eq!(f.gmt("spaced"), Some(at));
        assert_eq!(f.gmt("zulu"), Some(at));
        assert_eq!(f.timestamp_ms("ms"), Some(at));
        assert_eq!(f.object("nested").unwrap().int("a"), Some(1));
        let bs: Vec<i64> = f.objects("list").filter_map(|o| o.int("b")).collect();
        assert_eq!(bs, [2, 4]);
        assert_eq!(f.objects("absent").count(), 0);
    }

    #[test]
    fn serializes_back_exactly_and_debugs_names_only() {
        let original = json!({"a": 65, "b": 65.0, "c": null, "secret": "Synthetic Person"});
        let o = object(original.clone());
        assert_eq!(serde_json::to_value(&o).unwrap(), original);
        let shown = format!("{o:?}");
        assert!(
            shown.contains("secret") && !shown.contains("Synthetic"),
            "{shown}"
        );
    }

    record!(
        /// A test record with a required id.
        Thing,
        id: crate::ids::ActivityId = "thingId"
    );

    #[test]
    fn a_record_requires_its_id_and_round_trips() {
        let original = json!({"thingId": 42, "other": "Synthetic"});
        let thing: Thing = serde_json::from_value(original.clone()).unwrap();
        assert_eq!(thing.id().get(), 42);
        assert_eq!(serde_json::to_value(&thing).unwrap(), original);
        assert!(!format!("{thing:?}").contains("Synthetic"));

        let err =
            crate::decode::json::<Vec<Thing>>(br#"[{"thingId": 1}, {"thingId": 0}]"#).unwrap_err();
        assert!(
            matches!(err, crate::Error::Decode { ref path } if path == "[1].thingId"),
            "{err:?}"
        );
    }
}
