use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

const MAX_SEEN: usize = 5000;
const MAX_REMEMBERED: usize = 300;
const MAX_CACHE_ENTRIES: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemStatus {
    #[default]
    New,
    Pending,
    Done,
}

impl<'de> Deserialize<'de> for ItemStatus {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Value::deserialize(deserializer)?;
        Ok(match raw.as_str().map(str::to_ascii_lowercase).as_deref() {
            Some("pending") => Self::Pending,
            Some("done") => Self::Done,
            _ => Self::New,
        })
    }
}

fn text_field<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Null => String::new(),
        Value::String(text) => text,
        other => other.to_string(),
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    #[serde(default, deserialize_with = "text_field")]
    pub label: String,
    #[serde(default, deserialize_with = "text_field")]
    pub url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    #[serde(default, deserialize_with = "text_field")]
    pub target: String,
    #[serde(
        default,
        deserialize_with = "text_field",
        skip_serializing_if = "String::is_empty"
    )]
    pub label: String,
    #[serde(default, deserialize_with = "text_field")]
    pub draft: String,
}

impl Reply {
    #[must_use]
    pub fn is_usable(&self) -> bool {
        !self.target.trim().is_empty() && !self.draft.trim().is_empty()
    }
}

fn reply_field<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Reply>, D::Error> {
    let raw = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value::<Reply>(raw)
        .ok()
        .filter(Reply::is_usable))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    #[serde(default, deserialize_with = "text_field")]
    pub key: String,
    #[serde(default, deserialize_with = "text_field")]
    pub title: String,
    #[serde(default, deserialize_with = "text_field")]
    pub summary: String,
    #[serde(default, deserialize_with = "text_field")]
    pub verdict: String,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub status: ItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub followup_due: Option<String>,
    #[serde(
        default,
        deserialize_with = "reply_field",
        skip_serializing_if = "Option::is_none"
    )]
    pub reply: Option<Reply>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Problem {
    #[serde(default, deserialize_with = "text_field")]
    pub kind: String,
    #[serde(default, deserialize_with = "text_field")]
    pub source: String,
    #[serde(default, deserialize_with = "text_field")]
    pub detail: String,
}

fn optional_text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Null => None,
        Value::String(text) => Some(text),
        other => Some(other.to_string()),
    })
}

fn timestamp(text: &str) -> Option<i64> {
    text.trim()
        .parse::<jiff::Timestamp>()
        .ok()
        .map(jiff::Timestamp::as_millisecond)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportedEntry {
    pub value: Value,
    pub expires_at: Option<i64>,
}

fn cache_field<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, ReportedEntry>, D::Error> {
    let Value::Object(entries) = Value::deserialize(deserializer)? else {
        return Ok(BTreeMap::new());
    };
    Ok(entries
        .into_iter()
        .filter_map(|(name, entry)| {
            let Value::Object(mut fields) = entry else {
                return None;
            };
            let expires_at = fields
                .get("expires_at")
                .and_then(Value::as_str)
                .and_then(timestamp);
            let value = fields.remove("value").unwrap_or(Value::Null);
            Some((name, ReportedEntry { value, expires_at }))
        })
        .collect())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Report {
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default, deserialize_with = "text_field")]
    pub notes: String,
    #[serde(default)]
    pub problems: Vec<Problem>,
    #[serde(default, deserialize_with = "cache_field")]
    pub cache: BTreeMap<String, ReportedEntry>,
    #[serde(default, deserialize_with = "optional_text")]
    pub cursor: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub sleep_until: Option<String>,
}

impl Report {
    #[must_use]
    pub fn sleep_until_millis(&self) -> Option<i64> {
        self.sleep_until.as_deref().and_then(timestamp)
    }
}

impl Report {
    #[must_use]
    pub fn parse(reply: &str) -> Option<Self> {
        let trimmed = reply.trim();
        let parse = |text: &str| {
            serde_json::from_str::<Value>(text)
                .ok()
                .filter(Value::is_object)
                .and_then(|value| serde_json::from_value::<Self>(value).ok())
        };
        parse(trimmed).or_else(|| {
            let start = trimmed.find('{')?;
            let end = trimmed.rfind('}')?;
            (start < end)
                .then(|| parse(&trimmed[start..=end]))
                .flatten()
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub since: i64,
    pub next_check: i64,
    #[serde(default)]
    pub card: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cached {
    pub value: Value,
    pub expires_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchState {
    #[serde(default)]
    pub runs: u64,
    #[serde(default)]
    pub last_run: Option<i64>,
    #[serde(default)]
    pub last_success: Option<i64>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub seen: VecDeque<String>,
    #[serde(default)]
    pub pending: BTreeMap<String, Pending>,
    #[serde(default)]
    pub items: BTreeMap<String, Item>,
    #[serde(default)]
    pub recent: VecDeque<String>,
    #[serde(default)]
    pub cards: BTreeMap<String, String>,
    #[serde(default)]
    pub escalated: BTreeSet<String>,
    #[serde(default)]
    pub cache: BTreeMap<String, Cached>,
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default)]
    pub sleep_until: Option<i64>,
    #[serde(default)]
    pub last_tick: Option<i64>,
    #[serde(default)]
    pub last_scheduled: Option<i64>,
    #[serde(default)]
    pub closed_replies: BTreeSet<String>,
    #[serde(default)]
    pub edits: BTreeMap<String, String>,
    #[serde(default)]
    pub last_notes: Option<String>,
}

impl WatchState {
    #[must_use]
    pub fn schedule_anchor(&self) -> Option<i64> {
        self.last_scheduled
            .or_else(|| self.last_run.max(self.last_tick))
    }

    fn load(path: &Path) -> std::io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(std::io::Error::other),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    fn save(&self, path: &Path) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, path)
    }

    pub fn drop_expired(&mut self, now: i64) {
        self.cache.retain(|_, entry| entry.expires_at > now);
    }

    pub fn merge_cache(&mut self, reported: BTreeMap<String, ReportedEntry>, now: i64) {
        for (name, entry) in reported {
            match entry.expires_at.filter(|expires_at| *expires_at > now) {
                Some(expires_at) if !entry.value.is_null() => {
                    if self.cache.len() < MAX_CACHE_ENTRIES || self.cache.contains_key(&name) {
                        self.cache.insert(
                            name,
                            Cached {
                                value: entry.value,
                                expires_at,
                            },
                        );
                    }
                }
                _ => {
                    self.cache.remove(&name);
                }
            }
        }
    }

    #[must_use]
    pub fn sleeping(&self, now: i64) -> bool {
        self.sleep_until.is_some_and(|until| until > now)
    }

    #[must_use]
    pub fn has_seen(&self, key: &str) -> bool {
        self.seen.iter().any(|seen| seen == key)
    }

    pub fn mark_seen(&mut self, key: &str) {
        if self.has_seen(key) {
            return;
        }
        self.seen.push_back(key.to_owned());
        while self.seen.len() > MAX_SEEN {
            self.seen.pop_front();
        }
    }

    pub fn update(&mut self, item: Item, card: Option<i64>) {
        let reply = self
            .items
            .get(&item.key)
            .map_or_else(|| item.reply.clone(), |shown| shown.reply.clone());
        self.remember(Item { reply, ..item }, card);
    }

    pub fn remember(&mut self, item: Item, card: Option<i64>) {
        let key = item.key.clone();
        if let Some(card) = card {
            self.cards.insert(card.to_string(), key.clone());
        }
        self.items.insert(key.clone(), item);
        self.recent.retain(|recent| *recent != key);
        self.recent.push_back(key);
        while self.recent.len() > MAX_REMEMBERED {
            let Some(oldest) = self.recent.pop_front() else {
                break;
            };
            if self.pending.contains_key(&oldest) {
                self.recent.push_back(oldest);
                break;
            }
            self.items.remove(&oldest);
            self.closed_replies.remove(&oldest);
            let forgotten: Vec<String> = self
                .cards
                .iter()
                .filter(|(_, key)| **key == oldest)
                .map(|(card, _)| card.clone())
                .collect();
            self.cards.retain(|_, key| *key != oldest);
            self.edits.retain(|_, card| !forgotten.contains(card));
        }
    }
}

#[derive(Default)]
struct Stored {
    state: WatchState,
    damage: Option<String>,
    save_error: Option<String>,
}

impl Stored {
    fn take_fault(&mut self) -> Option<StateFault> {
        self.damage
            .take()
            .map(StateFault::Damaged)
            .or_else(|| self.save_error.clone().map(StateFault::Unsaved))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateFault {
    Damaged(String),
    Unsaved(String),
}

pub struct StateFiles {
    dir: PathBuf,
    files: Mutex<BTreeMap<String, Stored>>,
}

impl StateFiles {
    #[must_use]
    pub const fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            files: Mutex::new(BTreeMap::new()),
        }
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn open(&self, id: &str) -> Stored {
        let path = self.path(id);
        match WatchState::load(&path) {
            Ok(state) => Stored {
                state,
                ..Stored::default()
            },
            Err(error) => {
                let moved = std::fs::rename(&path, path.with_extension("json.damaged"));
                eprintln!(
                    "{}",
                    json!({ "event": "watch_state_damaged", "watch": id, "error": error.to_string(), "kept": moved.is_ok() })
                );
                Stored {
                    damage: Some(error.to_string()),
                    ..Stored::default()
                }
            }
        }
    }

    #[must_use]
    pub fn get(&self, id: &str) -> WatchState {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(id.to_owned())
            .or_insert_with(|| self.open(id))
            .state
            .clone()
    }

    pub fn change<T>(&self, id: &str, change: impl FnOnce(&mut WatchState) -> T) -> T {
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        let stored = files.entry(id.to_owned()).or_insert_with(|| self.open(id));
        let before = stored.state.clone();
        let result = change(&mut stored.state);
        if stored.state != before || stored.save_error.is_some() {
            let saved = stored.state.save(&self.path(id));
            stored.save_error = saved.err().map(|error| error.to_string());
            if let Some(error) = &stored.save_error {
                eprintln!(
                    "{}",
                    json!({ "event": "watch_state_not_saved", "watch": id, "error": error })
                );
            }
        }
        drop(files);
        result
    }

    pub fn take_fault(&self, id: &str) -> Option<StateFault> {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(id)
            .and_then(Stored::take_fault)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_parse_from_fenced_or_loose_replies() {
        let reply = "Here you go:\n```json\n{\"items\":[{\"key\":\"a\",\"title\":\"A\",\"status\":\"Pending\",\"verdict\":3}],\"notes\":\"n\"}\n```";
        let report = Report::parse(reply).unwrap();
        assert_eq!(report.items[0].status, ItemStatus::Pending);
        assert_eq!(report.items[0].verdict, "3");
        assert_eq!(report.notes, "n");
        assert!(Report::parse("no json here").is_none());
        assert!(Report::parse("[1,2]").is_none());
        let with_reply = Report::parse(
            "{\"items\":[{\"key\":\"a\",\"reply\":{\"target\":\"thread 1\",\"draft\":\"Done.\"}},{\"key\":\"b\",\"reply\":{\"target\":\"\",\"draft\":\"x\"}},{\"key\":\"c\",\"reply\":\"text\"}]}",
        )
        .unwrap();
        assert_eq!(
            with_reply.items[0].reply,
            Some(Reply {
                target: "thread 1".into(),
                label: String::new(),
                draft: "Done.".into()
            })
        );
        assert_eq!(with_reply.items[1].reply, None);
        assert_eq!(with_reply.items[2].reply, None);
    }

    #[test]
    fn seen_and_remembered_items_stay_bounded() {
        let mut state = WatchState::default();
        for index in 0..MAX_SEEN + 3 {
            state.mark_seen(&index.to_string());
        }
        assert_eq!(state.seen.len(), MAX_SEEN);
        assert!(!state.has_seen("0"));
        for index in 0..MAX_REMEMBERED + 2 {
            let key = index.to_string();
            state.remember(
                Item {
                    key,
                    ..Item::default()
                },
                i64::try_from(index).ok(),
            );
        }
        assert_eq!(state.items.len(), MAX_REMEMBERED);
        assert!(!state.cards.contains_key("0"));
        assert!(state.cards.contains_key("2"));
    }
}
