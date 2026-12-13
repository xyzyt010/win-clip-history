use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_ENTRIES: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryEntry {
    pub text: String,
    pub timestamp: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedHistory {
    #[serde(default)]
    entries: Vec<HistoryEntry>,
}

pub fn data_dir() -> PathBuf {
    if let Ok(x) = std::env::var("XDG_DATA_HOME") {
        if !x.trim().is_empty() {
            return PathBuf::from(x).join("win-clip-history");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".local/share/win-clip-history")
}

pub fn history_path() -> PathBuf {
    data_dir().join("history.json")
}

pub fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// History store: newest first, de-duplicated, capped at [`MAX_ENTRIES`],
/// persisted to `~/.local/share/win-clip-history/history.json`.
///
/// This is the pure (non-GUI) logic core and is unit-tested below.
#[derive(Debug, Clone)]
pub struct HistoryStore {
    pub entries: Vec<HistoryEntry>,
    path: PathBuf,
}

impl HistoryStore {
    pub fn load() -> Self {
        let path = history_path();
        let mut store = HistoryStore {
            entries: Vec::new(),
            path,
        };
        store.load_from_disk();
        store
    }

    pub fn load_from_disk(&mut self) {
        if let Ok(raw) = fs::read_to_string(&self.path) {
            if let Ok(parsed) = serde_json::from_str::<PersistedHistory>(&raw) {
                let mut entries = parsed.entries;
                // Defensive de-dup + cap on load, newest first as stored.
                let mut seen = std::collections::HashSet::new();
                entries.retain(|e| !e.text.trim().is_empty() && seen.insert(e.text.clone()));
                entries.truncate(MAX_ENTRIES);
                self.entries = entries;
                return;
            }
            // Legacy / plain-array fallback: [{"text":..,"timestamp":..}, ..]
            if let Ok(arr) = serde_json::from_str::<Vec<HistoryEntry>>(&raw) {
                let mut seen = std::collections::HashSet::new();
                let mut entries = arr;
                entries.retain(|e| !e.text.trim().is_empty() && seen.insert(e.text.clone()));
                entries.truncate(MAX_ENTRIES);
                self.entries = entries;
            }
        }
    }

    pub fn save(&self) {
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let payload = PersistedHistory {
            entries: self.entries.clone(),
        };
        if let Ok(json) = serde_json::to_string_pretty(&payload) {
            // Atomic-ish write: temp file in same dir, then rename.
            let tmp = self.path.with_extension("json.tmp");
            if fs::write(&tmp, json).is_ok() {
                let _ = fs::rename(&tmp, &self.path);
            }
        }
    }

    /// Insert `text` at the top. If it already exists anywhere in the
    /// history it is removed first (move-to-top de-dup). Returns true if
    /// the history actually changed (new text, or moved to top).
    pub fn push(&mut self, text: &str) -> bool {
        self.push_at(text, now_ts())
    }

    pub fn push_at(&mut self, text: &str, ts: i64) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        if let Some(first) = self.entries.first() {
            if first.text == text {
                return false; // already on top: no churn, no re-save
            }
        }
        self.entries.retain(|e| e.text != text);
        self.entries.insert(
            0,
            HistoryEntry {
                text: text.to_string(),
                timestamp: ts,
            },
        );
        self.entries.truncate(MAX_ENTRIES);
        self.save();
        true
    }

    /// Remove every entry and persist the empty list immediately.
    /// Returns true if there was anything to clear. The system clipboard
    /// itself is untouched (this only clears stored history).
    pub fn clear(&mut self) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        self.entries.clear();
        self.save();
        true
    }

    /// Remove the entry whose text matches exactly. Persists immediately.
    /// Returns true if an entry was removed.
    #[allow(dead_code)] // exercised by tests; delete path uses remove_at
    pub fn remove_text(&mut self, text: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.text != text);
        if self.entries.len() != before {
            self.save();
            true
        } else {
            false
        }
    }

    /// Remove the entry at `index` in the full (unfiltered) list.
    /// Persists immediately. Returns true if an entry was removed.
    pub fn remove_at(&mut self, index: usize) -> bool {
        if index >= self.entries.len() {
            return false;
        }
        self.entries.remove(index);
        self.save();
        true
    }

    /// Case-insensitive substring filter; empty query returns everything.
    pub fn filtered(&self, query: &str) -> Vec<HistoryEntry> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return self.entries.clone();
        }
        self.entries
            .iter()
            .filter(|e| e.text.to_lowercase().contains(&q))
            .cloned()
            .collect()
    }
}

/// Short preview for a card: first 2 lines / ~160 chars, ellipsis if cut.
/// Cards now show full text in per-item scrollable viewports; this helper
/// is retained (and unit-tested) for possible compact preview modes.
#[allow(dead_code)]
pub fn make_preview(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let total_lines = normalized.lines().count();
    let mut out = String::new();
    let mut chars = 0usize;
    let mut truncated = false;
    for (i, line) in normalized.lines().enumerate() {
        if i >= 2 {
            truncated = true;
            break;
        }
        if i > 0 {
            out.push('\n');
        }
        for ch in line.chars() {
            if chars >= 160 {
                truncated = true;
                break;
            }
            out.push(ch);
            chars += 1;
        }
        if truncated {
            break;
        }
    }
    if truncated || total_lines > 2 {
        out.push('\u{2026}');
    }
    if out.trim().is_empty() {
        out = normalized.chars().take(160).collect();
    }
    out
}

pub fn format_time(ts: i64) -> String {
    use chrono::{DateTime, Local, TimeZone};
    let Some(dt_utc) = DateTime::from_timestamp(ts, 0) else {
        return String::new();
    };
    let dt: DateTime<Local> = Local
        .from_utc_datetime(&dt_utc.naive_utc());
    let now = Local::now();
    if dt.date_naive() == now.date_naive() {
        dt.format("%H:%M today").to_string()
    } else if dt.date_naive() == now.date_naive() - chrono::Duration::days(1) {
        dt.format("%H:%M yesterday").to_string()
    } else {
        dt.format("%d %b %H:%M").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(text: &str) -> HistoryEntry {
        HistoryEntry {
            text: text.to_string(),
            timestamp: 0,
        }
    }

    fn store_with(items: &[&str]) -> HistoryStore {
        // Build without touching the real history: push_at saves, so use a
        // unique temp path per store (tests run in parallel).
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "win-clip-history-test-{}-{n}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&dir);
        let mut s = HistoryStore {
            entries: Vec::new(),
            path: dir.join("history.json"),
        };
        for (i, it) in items.iter().enumerate() {
            s.entries.push(HistoryEntry {
                text: it.to_string(),
                timestamp: i as i64,
            });
        }
        s
    }

    #[test]
    fn dedup_moves_to_top() {
        let mut s = store_with(&["a", "b", "c"]);
        assert!(s.push_at("b", 99));
        assert_eq!(s.entries.len(), 3);
        assert_eq!(s.entries[0].text, "b");
        assert_eq!(s.entries[0].timestamp, 99);
        assert_eq!(s.entries[1].text, "a");
    }

    #[test]
    fn no_duplicate_when_recopied() {
        let mut s = store_with(&[]);
        s.push_at("hello", 1);
        s.push_at("world", 2);
        s.push_at("hello", 3);
        assert_eq!(s.entries.len(), 2);
        assert_eq!(s.entries[0].text, "hello");
        let count = s.entries.iter().filter(|e| e.text == "hello").count();
        assert_eq!(count, 1);
    }

    #[test]
    fn caps_at_50() {
        let mut s = store_with(&[]);
        for i in 0..80 {
            s.push_at(&format!("item-{i}"), i);
        }
        assert_eq!(s.entries.len(), MAX_ENTRIES);
        assert_eq!(s.entries[0].text, "item-79");
        assert_eq!(s.entries[MAX_ENTRIES - 1].text, "item-30");
    }

    #[test]
    fn empty_and_whitespace_ignored() {
        let mut s = store_with(&[]);
        assert!(!s.push_at("", 1));
        assert!(!s.push_at("   \n\t ", 2));
        assert!(s.entries.is_empty());
    }

    #[test]
    fn same_top_is_noop() {
        let mut s = store_with(&[entry("top").text.as_str()]);
        // entries[0] is "top" with ts 0; re-pushing must not churn ts.
        assert!(!s.push_at("top", 12345));
        assert_eq!(s.entries[0].timestamp, 0);
    }

    #[test]
    fn filter_case_insensitive() {
        let mut s = store_with(&[]);
        s.push_at("Hello World", 1);
        s.push_at("goodbye", 2);
        s.push_at("HELLO again", 3);
        let f = s.filtered("hello");
        assert_eq!(f.len(), 2);
        assert_eq!(s.filtered("").len(), 3);
        assert_eq!(s.filtered("nope").len(), 0);
    }

    #[test]
    fn preview_truncates_long_text() {
        let long = "x".repeat(500);
        let p = make_preview(&long);
        assert!(p.ends_with('\u{2026}'));
        assert!(p.chars().count() <= 161);
        let multi = make_preview("l1\nl2\nl3\nl4\nl5");
        assert!(multi.ends_with('\u{2026}'));
        assert_eq!(multi, "l1\nl2\u{2026}");
        assert_eq!(make_preview("short"), "short");
        assert_eq!(make_preview("one\ntwo"), "one\ntwo");
    }

    #[test]
    fn clear_empties_and_persists() {
        let mut s = store_with(&[]);
        s.push_at("one", 1);
        s.push_at("two", 2);
        assert_eq!(s.entries.len(), 2);
        assert!(s.clear());
        assert!(s.entries.is_empty());
        // Persisted: a fresh store over the same file loads empty.
        let raw = fs::read_to_string(&s.path).unwrap();
        let parsed: PersistedHistory = serde_json::from_str(&raw).unwrap();
        assert!(parsed.entries.is_empty());
        // Clearing again is a no-op.
        assert!(!s.clear());
        // Store keeps working after a clear (next copy re-populates).
        s.push_at("three", 3);
        assert_eq!(s.entries.len(), 1);
        assert_eq!(s.entries[0].text, "three");
    }

    #[test]
    fn remove_by_text_and_index() {
        let mut s = store_with(&[]);
        s.push_at("alpha", 1);
        s.push_at("beta", 2);
        s.push_at("gamma", 3); // order: gamma, beta, alpha
        assert!(s.remove_text("beta"));
        assert_eq!(s.entries.len(), 2);
        assert!(!s.remove_text("beta")); // already gone
        assert!(!s.remove_text("nope"));
        // Persisted removal: file no longer contains beta.
        let raw = fs::read_to_string(&s.path).unwrap();
        assert!(!raw.contains("beta"));
        assert!(raw.contains("gamma"));
        // remove_at operates on the full list order.
        assert!(s.remove_at(0));
        assert_eq!(s.entries[0].text, "alpha");
        assert!(!s.remove_at(99)); // out of range: no-op, no panic
        assert_eq!(s.entries.len(), 1);
        // Removing under an active filter keeps remaining entries intact.
        s.push_at("alpha-two", 4);
        let f = s.filtered("alpha");
        assert_eq!(f.len(), 2);
        assert!(s.remove_text(&f[0].text));
        assert_eq!(s.filtered("alpha").len(), 1);
    }
}
