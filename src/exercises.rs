//! Garmin's exercise catalog: every strength exercise the workout editor
//! offers, by category, with display names and muscles (ADR-0002 §7).
//!
//! Fetched from the two public files Garmin's web app loads: the catalog
//! (`Exercises.json`: categories, their exercises and muscles) and the
//! English names (`exercise_types.properties`). No login, no account data,
//! nothing copied into this crate.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::client::Client;

const CATALOG_PATH: &[&str] = &["web-data", "exercises", "Exercises.json"];
const NAMES_PATH: &[&str] = &[
    "web-translations",
    "exercise_types",
    "exercise_types.properties",
];

/// One exercise, as workouts and exercise sets name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Exercise {
    /// Garmin's category key, e.g. `"BENCH_PRESS"`: exercise sets' and
    /// workout steps' `category`.
    pub category: String,
    /// Garmin's exercise key, e.g. `"BARBELL_BENCH_PRESS"`: exercise sets'
    /// `name`, workout steps' `exerciseName`.
    pub name: String,
    /// The English name the workout editor shows, e.g.
    /// `"Barbell Bench Press"`.
    pub display_name: Option<String>,
    /// The category's English name.
    pub category_display_name: Option<String>,
    /// Muscles mainly worked, as Garmin names them (`"CHEST"`, ...).
    pub primary_muscles: Vec<String>,
    /// Muscles also worked.
    pub secondary_muscles: Vec<String>,
}

/// The whole catalog, sorted by category, then exercise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exercises {
    exercises: Vec<Exercise>,
}

/// `Exercises.json` as far as it is read.
#[derive(Deserialize)]
struct Catalog {
    categories: HashMap<String, Category>,
}

#[derive(Deserialize)]
struct Category {
    #[serde(default)]
    exercises: HashMap<String, Muscles>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Muscles {
    #[serde(default)]
    primary_muscles: Vec<String>,
    #[serde(default)]
    secondary_muscles: Vec<String>,
}

impl Exercises {
    /// The catalog from Garmin's two files, as [`Client::exercises`]
    /// fetches them: for a caller that caches the files themselves.
    ///
    /// # Errors
    ///
    /// [`Error::Decode`] if `catalog_json` is not Garmin's catalog.
    pub fn from_garmin(catalog_json: &[u8], names_properties: &str) -> Result<Self, Error> {
        let catalog: Catalog = crate::decode::json(catalog_json)?;
        let names = parse_properties(names_properties);
        let mut exercises: Vec<Exercise> = catalog
            .categories
            .into_iter()
            .flat_map(|(category, entry)| {
                let names = &names;
                let category_name = names.get(&format!("category_type_{category}")).cloned();
                entry.exercises.into_iter().map(move |(name, muscles)| {
                    let display_name = names
                        .get(&format!("{category}_{name}"))
                        .or_else(|| names.get(&format!("exercise_type_{name}")))
                        .cloned();
                    Exercise {
                        category: category.clone(),
                        name,
                        display_name,
                        category_display_name: category_name.clone(),
                        primary_muscles: muscles.primary_muscles,
                        secondary_muscles: muscles.secondary_muscles,
                    }
                })
            })
            .collect();
        exercises.sort_by(|a, b| (&a.category, &a.name).cmp(&(&b.category, &b.name)));
        Ok(Self { exercises })
    }

    /// Every exercise.
    #[must_use]
    pub fn all(&self) -> &[Exercise] {
        &self.exercises
    }

    /// The category keys, sorted.
    #[must_use]
    pub fn categories(&self) -> Vec<&str> {
        let mut categories: Vec<&str> =
            self.exercises.iter().map(|e| e.category.as_str()).collect();
        categories.dedup();
        categories
    }

    /// Exercises whose display name or keys contain `term`, ignoring case;
    /// `"bench press"` also matches the key `BARBELL_BENCH_PRESS`.
    #[must_use]
    pub fn search(&self, term: &str) -> Vec<&Exercise> {
        let term = term.trim().to_lowercase();
        if term.is_empty() {
            return Vec::new();
        }
        let key_term = term.replace(' ', "_");
        self.exercises
            .iter()
            .filter(|e| {
                e.display_name
                    .as_deref()
                    .is_some_and(|n| n.to_lowercase().contains(&term))
                    || e.name.to_lowercase().contains(&key_term)
                    || e.category.to_lowercase().contains(&key_term)
            })
            .collect()
    }

    /// The exercise with these keys.
    #[must_use]
    pub fn find(&self, category: &str, name: &str) -> Option<&Exercise> {
        self.exercises
            .iter()
            .find(|e| e.category == category && e.name == name)
    }

    /// Whether the catalog has this category, and this exercise in it when
    /// `name` is given: what exercise sets and workout steps are checked
    /// against.
    #[must_use]
    pub fn contains(&self, category: &str, name: Option<&str>) -> bool {
        match name {
            Some(name) => self.find(category, name).is_some(),
            None => self.exercises.iter().any(|e| e.category == category),
        }
    }
}

/// A Java `.properties` file's keys and values: comments, line
/// continuations and backslash escapes (`\uXXXX` included) handled.
fn parse_properties(text: &str) -> HashMap<String, String> {
    let mut entries = HashMap::new();
    let mut logical = String::new();
    for line in text.lines() {
        let line = line.trim_start();
        if logical.is_empty() && (line.is_empty() || line.starts_with(['#', '!'])) {
            continue;
        }
        let trailing = line.len() - line.trim_end_matches('\\').len();
        if trailing % 2 == 1 {
            logical.push_str(&line[..line.len() - 1]);
            continue;
        }
        logical.push_str(line);
        if let Some((key, value)) = split_entry(&logical) {
            entries.insert(unescape(key), unescape(value.trim_start()));
        }
        logical.clear();
    }
    entries
}

/// Splits at the first unescaped `=` or `:`.
fn split_entry(line: &str) -> Option<(&str, &str)> {
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '=' | ':' => return Some((line[..i].trim_end(), &line[i + 1..])),
            _ => {}
        }
    }
    None
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('f') => out.push('\u{c}'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(c);
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

impl Client {
    /// Garmin's exercise catalog, fetched now: two public files, no login.
    /// Cache it; it changes a few times a year.
    ///
    /// # Errors
    ///
    /// [`Error::Decode`] if the catalog is not in the shape expected;
    /// [`Error::Upstream`], [`Error::Http`] if a file cannot be fetched.
    pub async fn exercises(&self) -> Result<Exercises, Error> {
        let catalog = self.get_public(CATALOG_PATH).await?;
        let names = self.get_public(NAMES_PATH).await?;
        let names = String::from_utf8_lossy(&names);
        Exercises::from_garmin(&catalog, &names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn properties_handle_comments_escapes_and_continuations() {
        let parsed = parse_properties(
            "# a comment\n! another\n\nplain=Plain Value\nspaced = Spaced\n\
             colon:Colon\nescaped\\=key=x\nunicode=Caf\\u00e9\n\
             continued=first \\\n    second\nquote=N' Out\n",
        );
        assert_eq!(parsed["plain"], "Plain Value");
        assert_eq!(parsed["spaced"], "Spaced");
        assert_eq!(parsed["colon"], "Colon");
        assert_eq!(parsed["escaped=key"], "x");
        assert_eq!(parsed["unicode"], "Café");
        assert_eq!(parsed["continued"], "first second");
        assert_eq!(parsed["quote"], "N' Out");
    }

    fn catalog() -> Exercises {
        let json = br#"{"categories": {
            "BENCH_PRESS": {"exercises": {
                "BARBELL_BENCH_PRESS": {"primaryMuscles": ["CHEST"], "secondaryMuscles": ["TRICEPS"]},
                "BENCH_PRESS": {"primaryMuscles": ["CHEST"], "secondaryMuscles": []}}},
            "SQUAT": {"primaryMuscles": [], "exercises": {
                "GOBLET_SQUAT": {"primaryMuscles": ["QUADS"]},
                "UNNAMED_SQUAT": {}}}}}"#;
        let names = "category_type_BENCH_PRESS=Bench Press\n\
                     BENCH_PRESS_BARBELL_BENCH_PRESS=Barbell Bench Press\n\
                     exercise_type_BENCH_PRESS=Bench Press\n\
                     SQUAT_GOBLET_SQUAT=Goblet Squat\n";
        Exercises::from_garmin(json, names).unwrap()
    }

    #[test]
    fn builds_a_sorted_catalog_with_names_and_fallbacks() {
        let c = catalog();
        let keys: Vec<(&str, &str)> = c
            .all()
            .iter()
            .map(|e| (e.category.as_str(), e.name.as_str()))
            .collect();
        assert_eq!(
            keys,
            [
                ("BENCH_PRESS", "BARBELL_BENCH_PRESS"),
                ("BENCH_PRESS", "BENCH_PRESS"),
                ("SQUAT", "GOBLET_SQUAT"),
                ("SQUAT", "UNNAMED_SQUAT"),
            ]
        );
        let barbell = c.find("BENCH_PRESS", "BARBELL_BENCH_PRESS").unwrap();
        assert_eq!(barbell.display_name.as_deref(), Some("Barbell Bench Press"));
        assert_eq!(
            barbell.category_display_name.as_deref(),
            Some("Bench Press")
        );
        assert_eq!(barbell.secondary_muscles, ["TRICEPS"]);
        // Falls back to the exercise-only name.
        let plain = c.find("BENCH_PRESS", "BENCH_PRESS").unwrap();
        assert_eq!(plain.display_name.as_deref(), Some("Bench Press"));
        assert_eq!(c.find("SQUAT", "UNNAMED_SQUAT").unwrap().display_name, None);
        assert_eq!(c.categories(), ["BENCH_PRESS", "SQUAT"]);
    }

    #[test]
    fn searches_names_and_keys_and_checks_membership() {
        let c = catalog();
        let names = |found: Vec<&Exercise>| -> Vec<String> {
            found.into_iter().map(|e| e.name.clone()).collect()
        };
        assert_eq!(names(c.search("goblet")), ["GOBLET_SQUAT"]);
        assert_eq!(names(c.search("BARBELL BENCH")), ["BARBELL_BENCH_PRESS"]);
        assert_eq!(names(c.search("unnamed")), ["UNNAMED_SQUAT"]);
        assert_eq!(c.search("squat").len(), 2);
        assert_eq!(c.search("  ").len(), 0);
        assert!(c.contains("SQUAT", None));
        assert!(c.contains("SQUAT", Some("GOBLET_SQUAT")));
        assert!(!c.contains("SQUAT", Some("BARBELL_BENCH_PRESS")));
        assert!(!c.contains("ROW", None));
    }
}
