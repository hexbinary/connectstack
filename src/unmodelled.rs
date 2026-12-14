//! The fields of a response that connectstack has no type for.
//!
//! Adapted from spinstack's `unmodelled.rs`, with one difference
//! (ADR-0002 §2): the fields are written back when the type is serialized,
//! so a typed view loses nothing of what Garmin sent.

use std::fmt;
use std::ops::Deref;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The fields of a response that connectstack does not model, by name, as
/// Garmin sent them.
///
/// Read it like a [`serde_json::Map`] (it dereferences to one). Its `Debug`
/// output lists only the field **names**: Garmin's responses carry the
/// account's name, location and GPS tracks, and `Debug` output ends up in
/// logs.
#[derive(Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct Unmodelled(Map<String, Value>);

impl Unmodelled {
    /// The fields as a plain JSON map.
    #[must_use]
    pub fn into_inner(self) -> Map<String, Value> {
        self.0
    }
}

impl Deref for Unmodelled {
    type Target = Map<String, Value>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl fmt::Debug for Unmodelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Unmodelled ")?;
        f.debug_set().entries(self.0.keys()).finish()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn debug_shows_names_never_values() {
        let fields: Unmodelled = serde_json::from_value(json!({
            "fullName": "Synthetic Person",
            "location": "Nowhere Synthetic",
        }))
        .unwrap();
        let shown = format!("{fields:?}");
        assert!(shown.contains("fullName"), "{shown}");
        assert!(!shown.contains("Synthetic"), "{shown}");
        assert_eq!(fields["location"], "Nowhere Synthetic");
    }

    #[test]
    fn serializes_back_as_it_came() {
        let original = json!({"a": 1, "b": [true, null], "c": {"d": "e"}});
        let fields: Unmodelled = serde_json::from_value(original.clone()).unwrap();
        assert_eq!(serde_json::to_value(&fields).unwrap(), original);
    }
}
