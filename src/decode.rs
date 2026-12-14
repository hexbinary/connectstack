//! Decoding Garmin's JSON (ADR-0002 §2). Adapted from spinstack's
//! `decode.rs`.

use std::sync::{Mutex, PoisonError};

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::Error;

/// A response type that keeps the fields it does not model.
pub(crate) trait Extra {
    /// The type's name, as logged.
    const NAME: &'static str;
    /// Fields connectstack does not model, by name.
    fn extra(&self) -> &Map<String, Value>;
    /// Calls [`log_unmodelled`] on each nested response type.
    fn log_nested(&self) {}
}

/// Implements [`Extra`] for a response type with an `extra` field; the
/// listed fields (each a `Vec` or an `Option` of response types) are logged
/// as nested types.
macro_rules! impl_extra {
    ($ty:ident $(, $nested:ident)*) => {
        impl $crate::decode::Extra for $ty {
            const NAME: &'static str = stringify!($ty);
            fn extra(&self) -> &serde_json::Map<String, serde_json::Value> {
                &self.extra
            }
            fn log_nested(&self) {
                $( (&self.$nested).into_iter().for_each($crate::decode::log_unmodelled); )*
            }
        }
    };
}
pub(crate) use impl_extra;

/// Decodes `bytes` as `T`, as [`json`] does, and logs the names of the
/// fields `T` does not model, at `debug`, once per type per process. Only
/// names are logged: values can be personal data.
pub(crate) fn typed<T: DeserializeOwned + Extra>(bytes: &[u8]) -> Result<T, Error> {
    let value: T = json(bytes)?;
    log_unmodelled(&value);
    Ok(value)
}

/// Logs `value`'s unmodelled field names, then its nested types'.
pub(crate) fn log_unmodelled<T: Extra>(value: &T) {
    log_names(T::NAME, value.extra());
    value.log_nested();
}

fn log_names(name: &'static str, extra: &Map<String, Value>) {
    static LOGGED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    if extra.is_empty() {
        return;
    }
    let mut logged = LOGGED.lock().unwrap_or_else(PoisonError::into_inner);
    if logged.contains(&name) {
        return;
    }
    logged.push(name);
    let fields: Vec<&str> = extra.keys().map(String::as_str).collect();
    tracing::debug!(r#type = name, ?fields, "fields connectstack does not model");
}

/// Decodes `bytes` as `T`. On failure the error names where decoding failed
/// (e.g. `access_token`), never the value found there, which can be
/// personal data or a token.
pub(crate) fn json<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    serde_path_to_error::deserialize(&mut deserializer).map_err(|err| Error::Decode {
        path: error_path(&err),
    })
}

/// Where decoding failed. A missing field is reported at its parent, so its
/// name is added from serde's message, ``missing field `name` ``, which
/// holds a field name only. No other message is read: they can quote the
/// value found.
fn error_path(err: &serde_path_to_error::Error<serde_json::Error>) -> String {
    let path = err.path().to_string();
    let message = err.inner().to_string();
    let missing = message
        .strip_prefix("missing field `")
        .and_then(|rest| rest.split_once('`'))
        .map(|(name, _)| name);
    match missing {
        Some(name) if path == "." => name.to_owned(),
        Some(name) => format!("{path}.{name}"),
        None => path,
    }
}

/// Whether a body means "nothing": empty (a 204) or JSON `null`, which
/// Garmin sends for a day without data.
pub(crate) fn is_nothing(bytes: &[u8]) -> bool {
    let trimmed = bytes.trim_ascii();
    trimmed.is_empty() || trimmed == b"null"
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Deserialize)]
    struct Outer {
        #[allow(dead_code)]
        items: Vec<Inner>,
    }

    #[derive(Debug, Deserialize)]
    struct Inner {
        #[allow(dead_code)]
        id: u32,
    }

    #[test]
    fn errors_name_the_path_not_the_value() {
        let err = json::<Outer>(br#"{"items": [{"id": 1}, {"id": "secret-value"}]}"#).unwrap_err();
        let Error::Decode { path } = &err else {
            panic!("expected Decode, got {err:?}");
        };
        assert_eq!(path, "items[1].id");
        assert!(!err.to_string().contains("secret-value"));
    }

    #[test]
    fn a_missing_field_is_named() {
        let err = json::<Outer>(br#"{"items": [{"id": 1}, {}]}"#).unwrap_err();
        assert!(
            matches!(err, Error::Decode { ref path } if path == "items[1].id"),
            "{err:?}"
        );
        let err = json::<Outer>(b"{}").unwrap_err();
        assert!(
            matches!(err, Error::Decode { ref path } if path == "items"),
            "{err:?}"
        );
    }

    #[test]
    fn empty_and_null_bodies_are_nothing() {
        assert!(is_nothing(b""));
        assert!(is_nothing(b" null\n"));
        assert!(!is_nothing(b"{}"));
        assert!(!is_nothing(b"[]"));
    }
}
