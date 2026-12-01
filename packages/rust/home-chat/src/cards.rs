use serde::{Deserialize, Serialize};

pub const MAX_ACTION_TEXT_CHARS: usize = 4000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardState {
    #[default]
    Open,
    Done,
    #[serde(other)]
    Expired,
}

impl CardState {
    #[must_use]
    pub const fn is_open(self) -> bool {
        matches!(self, Self::Open)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionStyle {
    Primary,
    Danger,
    #[default]
    #[serde(other)]
    Secondary,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardLink {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardAction {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub style: ActionStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardReply {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub draft: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<CardLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<CardAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<CardReply>,
    #[serde(default)]
    pub state: CardState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_note: Option<String>,
}

impl Card {
    #[must_use]
    pub fn action(&self, id: &str) -> Option<&CardAction> {
        self.actions.iter().find(|action| action.id == id)
    }

    #[must_use]
    pub fn settled(mut self, state: CardState, note: Option<String>) -> Self {
        self.state = state;
        self.state_note = note;
        self
    }

    #[must_use]
    pub fn noted(mut self, note: impl Into<String>) -> Self {
        self.state_note = Some(note.into());
        self
    }

    #[must_use]
    pub fn without(mut self, ids: &[&str]) -> Self {
        self.actions
            .retain(|action| !ids.contains(&action.id.as_str()));
        if self.actions.is_empty() && self.state.is_open() {
            self.state = CardState::Done;
        }
        self
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionRequest {
    #[serde(default)]
    pub text: Option<String>,
}
