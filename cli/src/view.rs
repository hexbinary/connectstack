//! Shaping results for an agent's context (ADR-0004 §3): a short summary
//! per item by default, Garmin's whole object with `--fields all`, and
//! `--fields a.b,c` to pick paths inside it. Adapted from spinstack's CLI.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::fail::CliError;

/// One item to print: the CLI's summary of it, and Garmin's object as it
/// came (ADR-0003).
pub(crate) struct Shown {
    pub(crate) summary: Value,
    pub(crate) raw: Value,
}

impl Shown {
    pub(crate) fn new(summary: Value, raw: Value) -> Self {
        Self { summary, raw }
    }
}

/// Which fields to print, from `--fields`.
pub(crate) enum Fields {
    /// The command's defaults.
    Default,
    /// Every field (`--fields all`).
    All,
    /// Exactly these dotted paths.
    Pick(Vec<String>),
}

impl Fields {
    pub(crate) fn parse(arg: Option<&str>) -> Result<Self, CliError> {
        match arg.map(str::trim) {
            None => Ok(Self::Default),
            Some("all") => Ok(Self::All),
            Some(list) => {
                let picked: Vec<String> = list
                    .split(',')
                    .map(str::trim)
                    .filter(|f| !f.is_empty())
                    .map(str::to_owned)
                    .collect();
                if picked.is_empty() {
                    return Err(CliError::invalid_input("--fields", "no field named"));
                }
                Ok(Self::Pick(picked))
            }
        }
    }

    /// The value to print for each shown item: its summary by default,
    /// Garmin's object for `all`, the picked paths of Garmin's object
    /// otherwise. A picked name the data does not have is an error naming
    /// the ones it does.
    pub(crate) fn select(&self, shown: Vec<Shown>) -> Result<Vec<Value>, CliError> {
        match self {
            Self::Default => Ok(shown.into_iter().map(|s| s.summary).collect()),
            Self::All => Ok(shown.into_iter().map(|s| s.raw).collect()),
            Self::Pick(picked) => {
                let paths: Vec<&str> = picked.iter().map(String::as_str).collect();
                let tree = Tree::from_paths(&paths);
                if let Some(first) = shown.first() {
                    tree.check(&first.raw, "")?;
                }
                Ok(shown.iter().map(|s| tree.keep(&s.raw)).collect())
            }
        }
    }
}

/// Requested paths as a tree: `ride.title` and `ride.duration` share
/// `ride`.
#[derive(Default)]
struct Tree {
    whole: bool,
    children: BTreeMap<String, Tree>,
}

impl Tree {
    fn from_paths(paths: &[&str]) -> Self {
        let mut tree = Self::default();
        for path in paths {
            let mut node = &mut tree;
            for part in path.split('.') {
                node = node.children.entry(part.to_owned()).or_default();
            }
            node.whole = true;
        }
        tree
    }

    /// `value` with only the requested paths; a list keeps them in each
    /// element. Absent paths are left out.
    fn keep(&self, value: &Value) -> Value {
        if self.whole || self.children.is_empty() {
            return value.clone();
        }
        match value {
            Value::Object(map) => Value::Object(
                self.children
                    .iter()
                    .filter_map(|(key, child)| map.get(key).map(|v| (key.clone(), child.keep(v))))
                    .collect(),
            ),
            Value::Array(items) => Value::Array(items.iter().map(|v| self.keep(v)).collect()),
            other => other.clone(),
        }
    }

    /// Every requested name exists where the data can show it.
    fn check(&self, value: &Value, prefix: &str) -> Result<(), CliError> {
        if self.children.is_empty() {
            return Ok(());
        }
        match value {
            Value::Object(map) => {
                for (key, child) in &self.children {
                    let Some(inner) = map.get(key) else {
                        let known: Vec<&str> = map.keys().map(String::as_str).collect();
                        return Err(CliError::invalid_input(
                            "--fields",
                            format!(
                                "no field `{prefix}{key}`; fields here: {}",
                                known.join(", ")
                            ),
                        )
                        .with("valid", known));
                    };
                    child.check(inner, &format!("{prefix}{key}."))?;
                }
                Ok(())
            }
            Value::Array(items) => match items.iter().find(|v| !v.is_null()) {
                Some(first) => self.check(first, prefix),
                None => Ok(()),
            },
            Value::Null => Ok(()),
            _ => Err(CliError::invalid_input(
                "--fields",
                format!("`{}` has no fields inside it", prefix.trim_end_matches('.')),
            )),
        }
    }
}

/// A list ready to print: its items, and how to get more.
pub(crate) struct List {
    pub(crate) items: Vec<Shown>,
    /// The flags that fetch the next page, when there may be one.
    pub(crate) next: Option<String>,
}

/// Any serializable result as JSON.
pub(crate) fn json<T: Serialize>(value: &T) -> Result<Value, CliError> {
    serde_json::to_value(value)
        .map_err(|err| CliError::internal(format!("encoding a result: {err}")))
}

/// Flattens nested objects to dotted keys, for tables.
pub(crate) fn flatten(value: &Value) -> Map<String, Value> {
    fn walk(prefix: &str, value: &Value, out: &mut Map<String, Value>) {
        match value {
            Value::Object(map) if !map.is_empty() => {
                for (key, inner) in map {
                    let path = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    walk(&path, inner, out);
                }
            }
            other => {
                out.insert(prefix.to_owned(), other.clone());
            }
        }
    }
    let mut out = Map::new();
    walk("", value, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn picked(fields: &str, raw: Value) -> Result<Value, CliError> {
        let shown = vec![Shown::new(json!({"summary": true}), raw)];
        Ok(Fields::parse(Some(fields))?.select(shown)?.remove(0))
    }

    #[test]
    fn dotted_paths_pick_inside_garmins_object() {
        let raw = json!({
            "activityId": 1, "summaryDTO": {"duration": 60.0, "distance": 5.0},
            "laps": [{"n": 1, "d": 2}, {"n": 2, "d": 3}],
        });
        assert_eq!(
            picked("activityId,summaryDTO.duration,laps.n", raw).unwrap(),
            json!({"activityId": 1, "summaryDTO": {"duration": 60.0}, "laps": [{"n": 1}, {"n": 2}]})
        );
    }

    #[test]
    fn an_unknown_field_is_an_error_listing_the_known_ones() {
        let err = picked("activityId,nmae", json!({"activityId": 1, "name": "x"})).unwrap_err();
        let shown = format!("{err:?}");
        assert!(shown.contains("nmae") && shown.contains("name"), "{shown}");
    }

    #[test]
    fn default_is_the_summary_and_all_is_the_object() {
        let raw = json!({"a": 1});
        let shown = || vec![Shown::new(json!({"s": 2}), raw.clone())];
        assert_eq!(Fields::Default.select(shown()).unwrap(), [json!({"s": 2})]);
        assert_eq!(
            Fields::All.select(shown()).unwrap(),
            std::slice::from_ref(&raw)
        );
    }
}
