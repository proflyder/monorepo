use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

const MAX_SEEN: usize = 5000;
const MAX_REMEMBERED: usize = 300;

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
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Problem {
    #[serde(default, deserialize_with = "text_field")]
    pub kind: String,
    #[serde(default, deserialize_with = "text_field")]
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Report {
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default, deserialize_with = "text_field")]
    pub notes: String,
    #[serde(default)]
    pub problems: Vec<Problem>,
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
}

impl WatchState {
    #[must_use]
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, path)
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
            self.cards.retain(|_, key| *key != oldest);
        }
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
