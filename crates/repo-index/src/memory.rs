//! Persisted project memory.
//!
//! [`MemoryStore`] keeps a list of [`MemoryFact`]s next to a project. Facts
//! added from model output start as *suggestions* (`confirmed = false`) and are
//! only used in prompts after a human (or a later review step) confirms them.
//! [`MemoryStore::save`] is atomic: it writes a temporary file in the same
//! directory and renames it over the destination.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::RepoIndexError;

/// One remembered fact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryFact {
    /// Stable identifier, deterministic from the fact's content.
    pub id: String,
    /// Human-readable fact.
    pub text: String,
    /// Optional category, for example `convention` or `decision`.
    pub kind: Option<String>,
    /// Whether a human confirmed the fact. Suggestions are `false`.
    pub confirmed: bool,
    /// Where the fact came from, for example `review` or a file path.
    pub source: Option<String>,
    /// Creation time as UTC RFC 3339.
    pub created_at: String,
}

/// A memory file loaded into memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryStore {
    /// Backing JSON file.
    pub path: PathBuf,
    /// Facts in insertion order.
    pub facts: Vec<MemoryFact>,
}

impl MemoryStore {
    /// Load a memory file.
    ///
    /// A missing file (or an empty one) yields an empty store. Malformed JSON is
    /// an error. Both a bare array of facts and `{ "facts": [...] }` are
    /// accepted.
    pub fn load(path: impl Into<PathBuf>) -> Result<Self, RepoIndexError> {
        let path = path.into();
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    path,
                    facts: Vec::new(),
                });
            }
            Err(error) => return Err(error.into()),
        };
        if text.trim().is_empty() {
            return Ok(Self {
                path,
                facts: Vec::new(),
            });
        }

        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|error| json_error(&path, &error))?;
        let facts_value = if value.is_array() {
            value
        } else if let Some(facts) = value.get("facts") {
            facts.clone()
        } else {
            return Err(RepoIndexError::Json {
                path: path.display().to_string(),
                message: "expected an array of facts or an object with a \"facts\" field"
                    .to_string(),
            });
        };
        let facts: Vec<MemoryFact> =
            serde_json::from_value(facts_value).map_err(|error| json_error(&path, &error))?;
        Ok(Self { path, facts })
    }

    /// Build a store from already-known facts without touching the filesystem.
    pub fn from_facts(path: impl Into<PathBuf>, facts: Vec<MemoryFact>) -> Self {
        Self {
            path: path.into(),
            facts,
        }
    }

    /// Write the store atomically.
    pub fn save(&self) -> Result<(), RepoIndexError> {
        let document = serde_json::json!({ "version": 1, "facts": self.facts });
        let json = serde_json::to_string_pretty(&document)
            .map_err(|error| json_error(&self.path, &error))?;

        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let file_name = self
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "memory.json".to_string());
        let temp = self
            .path
            .with_file_name(format!(".{file_name}.{}.{counter}.tmp", std::process::id()));

        fs::write(&temp, json.as_bytes())?;
        if let Err(error) = fs::rename(&temp, &self.path) {
            let _ = fs::remove_file(&temp);
            return Err(error.into());
        }
        Ok(())
    }

    /// Facts to show: confirmed ones, plus suggestions when requested.
    pub fn list(&self, include_suggested: bool) -> Vec<&MemoryFact> {
        self.facts
            .iter()
            .filter(|fact| include_suggested || fact.confirmed)
            .collect()
    }

    /// Add an unconfirmed suggestion and return it.
    ///
    /// The id is derived from `kind`, `source` and the trimmed text, so the same
    /// suggestion gets the same id in a fresh store. A numeric suffix keeps ids
    /// unique inside one store.
    pub fn add_suggestion(
        &mut self,
        text: impl Into<String>,
        source: Option<String>,
        kind: Option<String>,
    ) -> MemoryFact {
        let text = text.into();
        let seed = format!(
            "{}|{}|{}",
            kind.as_deref().unwrap_or(""),
            source.as_deref().unwrap_or(""),
            text.trim()
        );
        let base = fnv1a(&seed);
        let mut id = format!("mem-{base:016x}");
        let mut suffix = 2u32;
        while self.facts.iter().any(|fact| fact.id == id) {
            id = format!("mem-{base:016x}-{suffix}");
            suffix += 1;
        }

        let fact = MemoryFact {
            id,
            text,
            kind,
            confirmed: false,
            source,
            created_at: now_rfc3339(),
        };
        self.facts.push(fact.clone());
        fact
    }

    /// Mark a fact as confirmed.
    pub fn confirm(&mut self, id: &str) -> Result<(), RepoIndexError> {
        let fact = self
            .facts
            .iter_mut()
            .find(|fact| fact.id == id)
            .ok_or_else(|| RepoIndexError::FactNotFound(id.to_string()))?;
        fact.confirmed = true;
        Ok(())
    }

    /// Remove a fact. Returns whether it existed.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.facts.len();
        self.facts.retain(|fact| fact.id != id);
        self.facts.len() != before
    }

    /// Replace the text of a fact.
    pub fn edit(&mut self, id: &str, text: impl Into<String>) -> Result<(), RepoIndexError> {
        let fact = self
            .facts
            .iter_mut()
            .find(|fact| fact.id == id)
            .ok_or_else(|| RepoIndexError::FactNotFound(id.to_string()))?;
        fact.text = text.into();
        Ok(())
    }

    /// Render the facts as a markdown block for a prompt.
    ///
    /// Suggestions are only included when `include_suggested` is true, and are
    /// then prefixed with `[suggested]`.
    pub fn render_prompt(&self, include_suggested: bool) -> String {
        let mut lines = vec!["## Project memory".to_string()];
        for fact in self.list(include_suggested) {
            let prefix = if fact.confirmed {
                "- "
            } else {
                "- [suggested] "
            };
            lines.push(format!("{prefix}{}", fact.text.trim()));
        }
        let mut out = lines.join("\n");
        out.push('\n');
        out
    }
}

fn json_error(path: &Path, error: &serde_json::Error) -> RepoIndexError {
    RepoIndexError::Json {
        path: path.display().to_string(),
        message: error.to_string(),
    }
}

fn fnv1a(value: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn now_rfc3339() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    rfc3339_from_unix_seconds(seconds)
}

fn rfc3339_from_unix_seconds(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant's `civil_from_days`: days since 1970-01-01 to (year, month, day).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_store(dir: &tempfile::TempDir) -> MemoryStore {
        MemoryStore::load(dir.path().join("memory.json")).unwrap()
    }

    #[test]
    fn missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = open_store(&dir);
        assert!(store.facts.is_empty());
        assert_eq!(store.list(false).len(), 0);
    }

    #[test]
    fn suggestions_are_not_listed_until_confirmed() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open_store(&dir);
        let fact = store.add_suggestion(
            "Use UTF-8",
            Some("review".to_string()),
            Some("convention".to_string()),
        );
        assert!(!fact.confirmed);
        assert_eq!(store.list(false).len(), 0);
        assert_eq!(store.list(true).len(), 1);

        store.confirm(&fact.id).unwrap();
        assert_eq!(store.list(false).len(), 1);
        assert!(store.list(false)[0].confirmed);
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open_store(&dir);
        let fact = store.add_suggestion("fact one", Some("src".to_string()), None);
        store.confirm(&fact.id).unwrap();
        store.add_suggestion("fact two", None, Some("todo".to_string()));
        store.save().unwrap();

        let loaded = open_store(&dir);
        assert_eq!(loaded.facts, store.facts);
        assert_eq!(loaded.facts.len(), 2);
        assert!(loaded.facts[0].confirmed);
        assert!(!loaded.facts[1].confirmed);
    }

    #[test]
    fn edit_and_remove() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open_store(&dir);
        let fact = store.add_suggestion("old", None, None);
        store.edit(&fact.id, "new").unwrap();
        assert_eq!(store.facts[0].text, "new");
        assert!(store.remove(&fact.id));
        assert!(!store.remove(&fact.id));
        assert!(store.facts.is_empty());
    }

    #[test]
    fn unknown_ids_are_errors() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open_store(&dir);
        assert!(matches!(
            store.confirm("nope"),
            Err(RepoIndexError::FactNotFound(_))
        ));
        assert!(matches!(
            store.edit("nope", "x"),
            Err(RepoIndexError::FactNotFound(_))
        ));
    }

    #[test]
    fn malformed_json_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.json");
        fs::write(&path, "{ not json").unwrap();
        assert!(matches!(
            MemoryStore::load(&path),
            Err(RepoIndexError::Json { .. })
        ));
    }

    #[test]
    fn bare_array_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.json");
        let fact = MemoryFact {
            id: "mem-1".into(),
            text: "hello".into(),
            kind: None,
            confirmed: true,
            source: None,
            created_at: "2024-01-01T00:00:00Z".into(),
        };
        fs::write(&path, serde_json::to_string(&vec![fact.clone()]).unwrap()).unwrap();
        let loaded = MemoryStore::load(&path).unwrap();
        assert_eq!(loaded.facts, vec![fact]);
    }

    #[test]
    fn save_is_atomic_and_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open_store(&dir);
        let fact = store.add_suggestion("first", None, None);
        store.save().unwrap();
        store.edit(&fact.id, "second").unwrap();
        store.save().unwrap();

        let entries: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["memory.json".to_string()]);
        let loaded = open_store(&dir);
        assert_eq!(loaded.facts[0].text, "second");
    }

    #[test]
    fn json_uses_camel_case_fields() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open_store(&dir);
        store.add_suggestion("x", Some("s".into()), Some("k".into()));
        store.save().unwrap();
        let text = fs::read_to_string(dir.path().join("memory.json")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let fact = &value["facts"][0];
        assert!(fact.get("createdAt").is_some());
        assert!(fact.get("confirmed").is_some());
        assert!(fact.get("created_at").is_none());
    }

    #[test]
    fn ids_are_deterministic_for_the_same_suggestion() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = open_store(&dir);
        let mut second = open_store(&dir);
        let a = first.add_suggestion("same", Some("s".into()), Some("k".into()));
        let b = second.add_suggestion("same", Some("s".into()), Some("k".into()));
        assert_eq!(a.id, b.id);
        assert!(a.id.starts_with("mem-"));

        // Duplicates inside one store get distinct ids.
        let c = first.add_suggestion("same", Some("s".into()), Some("k".into()));
        assert_ne!(a.id, c.id);
    }

    #[test]
    fn render_prompt_marks_suggestions() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open_store(&dir);
        let confirmed = store.add_suggestion("confirmed fact", None, None);
        store.confirm(&confirmed.id).unwrap();
        store.add_suggestion("maybe fact", None, None);

        let prompt = store.render_prompt(false);
        assert!(prompt.starts_with("## Project memory"));
        assert!(prompt.contains("- confirmed fact"));
        assert!(!prompt.contains("maybe fact"));
        assert!(!prompt.contains("[suggested]"));

        let prompt = store.render_prompt(true);
        assert!(prompt.contains("- [suggested] maybe fact"));
        assert!(prompt.contains("- confirmed fact"));
    }

    #[test]
    fn render_prompt_without_facts_is_just_the_header() {
        let dir = tempfile::tempdir().unwrap();
        let store = open_store(&dir);
        assert_eq!(store.render_prompt(true), "## Project memory\n");
    }

    #[test]
    fn timestamps_are_utc_rfc3339() {
        assert_eq!(rfc3339_from_unix_seconds(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            rfc3339_from_unix_seconds(1_700_000_000),
            "2023-11-14T22:13:20Z"
        );
        let now = now_rfc3339();
        assert!(now.ends_with('Z'), "{now}");
        assert_eq!(now.len(), 20, "{now}");
    }
}
