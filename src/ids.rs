//! Garmin identifiers.
//!
//! Each kind of id is its own type (a *newtype*), so an [`ActivityId`]
//! cannot be passed where a [`WorkoutId`] is expected: the compiler catches
//! the mix-up. Garmin's ids are positive integers; they are checked when
//! created, so code holding one knows it is safe to put in a URL path.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The text or number is not a valid id of the expected kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("invalid {kind}")]
pub struct ParseIdError {
    kind: &'static str,
}

/// Garmin sends ids as numbers, and sometimes as strings of digits.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawId {
    Number(u64),
    Text(String),
}

/// Defines a positive-integer id type with parsing, display and serde.
///
/// A `macro_rules!` macro writes the same code for each type, so the id
/// types below cannot drift apart.
macro_rules! numeric_id {
    ($(#[$doc:meta])* $name:ident, $kind:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(u64);

        impl $name {
            /// The id, if `value` is a valid one (not zero).
            ///
            /// # Errors
            ///
            /// [`ParseIdError`] for zero.
            pub fn new(value: u64) -> Result<Self, ParseIdError> {
                if value == 0 {
                    Err(ParseIdError { kind: $kind })
                } else {
                    Ok(Self(value))
                }
            }

            /// The id as a number.
            #[must_use]
            pub fn get(self) -> u64 {
                self.0
            }
        }

        impl FromStr for $name {
            type Err = ParseIdError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                // Digits only: `u64::from_str` would also accept a `+`.
                if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(ParseIdError { kind: $kind });
                }
                s.parse::<u64>()
                    .map_err(|_| ParseIdError { kind: $kind })
                    .and_then(Self::new)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        // Written back as a number, as Garmin sends it.
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_u64(self.0)
            }
        }

        // Read through the same checks as user input.
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                match RawId::deserialize(deserializer)? {
                    RawId::Number(n) => Self::new(n),
                    RawId::Text(s) => s.parse(),
                }
                .map_err(serde::de::Error::custom)
            }
        }
    };
}

numeric_id!(
    /// An activity: one recorded session.
    ActivityId,
    "activity id"
);
numeric_id!(
    /// A workout in the account's workout library.
    WorkoutId,
    "workout id"
);
numeric_id!(
    /// A device registered to the account (Garmin's `deviceId`).
    DeviceId,
    "device id"
);
numeric_id!(
    /// A workout placed on the calendar.
    ScheduleId,
    "schedule id"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_digits_only_and_never_zero() {
        assert_eq!("12345".parse::<ActivityId>().unwrap().get(), 12345);
        for bad in [
            "",
            "0",
            "+5",
            "-5",
            "1.5",
            "12a",
            " 5",
            "99999999999999999999",
        ] {
            assert!(bad.parse::<ActivityId>().is_err(), "{bad:?}");
        }
        assert!(WorkoutId::new(0).is_err());
    }

    #[test]
    fn reads_numbers_and_digit_strings_and_writes_numbers() {
        let id: DeviceId = serde_json::from_str("42").unwrap();
        assert_eq!(id, serde_json::from_str::<DeviceId>("\"42\"").unwrap());
        assert_eq!(serde_json::to_string(&id).unwrap(), "42");
        assert!(serde_json::from_str::<DeviceId>("0").is_err());
        assert!(serde_json::from_str::<DeviceId>("\"x\"").is_err());
        assert_eq!(id.to_string(), "42");
    }
}
