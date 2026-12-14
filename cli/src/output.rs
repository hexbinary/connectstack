//! Results on stdout: compact JSON when piped, aligned text at a terminal
//! (ADR-0004 §3). A closed pipe (`| head`) is not an error. Adapted from
//! spinstack's CLI.

use std::fmt::Write as _;
use std::io::{IsTerminal as _, Write as _};

use connectstack::Timestamp;
use serde_json::{Map, Value, json};

use crate::args::Format;
use crate::fail::CliError;
use crate::view::{self, Fields, List, Shown};

pub(crate) struct Output {
    format: Format,
    fields: Fields,
}

impl Output {
    pub(crate) fn new(format: Option<Format>, fields: Fields) -> Self {
        let format = format.unwrap_or_else(|| {
            if std::io::stdout().is_terminal() {
                Format::Table
            } else {
                Format::Json
            }
        });
        Self { format, fields }
    }

    /// Prints a fixed-shape report (auth, cache, schema): `--fields` does
    /// not apply.
    pub(crate) fn object(&self, value: &Value) {
        Self::write(&match self.format {
            Format::Json | Format::Ndjson => format!("{value}\n"),
            Format::Table => table_item(value),
        });
    }

    /// Prints one result, with `cached_at` if it came from the cache.
    pub(crate) fn item(&self, shown: Shown, cached_at: Option<Timestamp>) -> Result<(), CliError> {
        let mut value = self.fields.select(vec![shown])?.remove(0);
        if let (Some(at), Value::Object(map)) = (cached_at, &mut value) {
            map.insert("cached_at".to_owned(), json!(at.to_string()));
        }
        self.object(&value);
        Ok(())
    }

    /// Prints a list: `{"count", "next", "cached_at", "items": [...]}` as
    /// JSON, one item per line as NDJSON, rows as a table.
    pub(crate) fn list(&self, list: List, cached_at: Option<Timestamp>) -> Result<(), CliError> {
        let items = self.fields.select(list.items)?;
        let text = match self.format {
            Format::Json => {
                let mut envelope = Map::new();
                envelope.insert("count".to_owned(), json!(items.len()));
                if let Some(next) = &list.next {
                    envelope.insert("next".to_owned(), json!(next));
                }
                if let Some(at) = cached_at {
                    envelope.insert("cached_at".to_owned(), json!(at.to_string()));
                }
                envelope.insert("items".to_owned(), Value::Array(items));
                format!("{}\n", Value::Object(envelope))
            }
            Format::Ndjson => items.iter().fold(String::new(), |mut text, item| {
                let _ = writeln!(text, "{item}");
                text
            }),
            Format::Table => {
                let mut text = table_rows(&items);
                let _ = write!(text, "\n{} shown", items.len());
                if let Some(next) = &list.next {
                    let _ = write!(text, "; next: {next}");
                }
                if let Some(at) = cached_at {
                    let _ = write!(text, "; cached at {at}");
                }
                text.push('\n');
                text
            }
        };
        Self::write(&text);
        Ok(())
    }

    /// Prints a write's report. As a table, the first line says plainly
    /// whether the account changed.
    pub(crate) fn write_report(&self, report: &Value, performed: bool) {
        let text = match self.format {
            Format::Json | Format::Ndjson => format!("{report}\n"),
            Format::Table => {
                let banner = if performed {
                    "WROTE TO YOUR GARMIN ACCOUNT"
                } else {
                    "DRY RUN: NOTHING WAS CHANGED"
                };
                format!("{banner}\n{}", table_item(&report["write"]))
            }
        };
        Self::write(&text);
    }

    fn write(text: &str) {
        let _ = std::io::stdout().lock().write_all(text.as_bytes());
    }
}

fn cell(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "-".to_owned(),
        other => other.to_string(),
    }
}

/// `key  value` lines, nested objects as dotted keys.
fn table_item(value: &Value) -> String {
    let Value::Object(_) = value else {
        return format!("{}\n", cell(value));
    };
    let flat = view::flatten(value);
    let width = flat.keys().map(String::len).max().unwrap_or(0);
    flat.iter().fold(String::new(), |mut text, (key, value)| {
        let _ = writeln!(text, "{key:<width$}  {}", cell(value));
        text
    })
}

/// One row per item, one column per (dotted) field.
fn table_rows(items: &[Value]) -> String {
    let rows: Vec<Map<String, Value>> = items.iter().map(view::flatten).collect();
    let mut columns: Vec<String> = Vec::new();
    for row in &rows {
        for key in row.keys() {
            if !columns.contains(key) {
                columns.push(key.clone());
            }
        }
    }
    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            columns
                .iter()
                .map(|c| row.get(c).map_or_else(String::new, cell))
                .collect()
        })
        .collect();
    let widths: Vec<usize> = columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            cells
                .iter()
                .map(|r| r[i].chars().count())
                .chain([c.len()])
                .max()
                .unwrap_or(0)
                .min(60)
        })
        .collect();
    let mut text = String::new();
    let line = |text: &mut String, values: &[String]| {
        let parts: Vec<String> = values
            .iter()
            .zip(&widths)
            .map(|(v, w)| {
                let v: String = v.chars().take(*w).collect();
                format!("{v:<w$}")
            })
            .collect();
        let _ = writeln!(text, "{}", parts.join("  ").trim_end());
    };
    line(&mut text, &columns);
    for row in &cells {
        line(&mut text, row);
    }
    text
}
