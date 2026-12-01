use serde::{Deserialize, Serialize};

pub const MAX_SUGGESTIONS: usize = 3;
pub const MAX_SUGGESTION_CHARS: usize = 40;
pub const MARKER_OPEN: &str = "[[suggest:";
pub const MARKER_CLOSE: &str = "]]";
pub const MARKER_SEPARATOR: char = '|';

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SuggestionKind {
    Command,
    #[default]
    #[serde(other)]
    Text,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub kind: SuggestionKind,
}

impl Suggestion {
    #[must_use]
    pub fn new(label: impl Into<String>, text: impl Into<String>) -> Self {
        let text = text.into();
        let kind = kind_of(&text);
        Self {
            label: label.into(),
            text,
            kind,
        }
    }

    #[must_use]
    pub fn of_text(text: &str) -> Option<Self> {
        let text = text.trim();
        let fits = !text.is_empty() && text.chars().count() <= MAX_SUGGESTION_CHARS;
        fits.then(|| Self::new(text, text))
    }
}

fn kind_of(text: &str) -> SuggestionKind {
    match text.starts_with('/') {
        true => SuggestionKind::Command,
        false => SuggestionKind::Text,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stripped {
    pub text: String,
    pub suggestions: Vec<Suggestion>,
}

#[must_use]
pub fn strip(reply: &str) -> Stripped {
    let trimmed = reply.trim_end();
    let marker = trimmed
        .strip_suffix(MARKER_CLOSE)
        .and_then(|body| body.rfind(MARKER_OPEN).map(|start| (start, body)));
    let Some((start, body)) = marker else {
        return Stripped {
            text: reply.to_owned(),
            suggestions: Vec::new(),
        };
    };
    let suggestions = body[start + MARKER_OPEN.len()..]
        .split(MARKER_SEPARATOR)
        .filter_map(Suggestion::of_text)
        .take(MAX_SUGGESTIONS)
        .collect();
    Stripped {
        text: body[..start].trim_end().to_owned(),
        suggestions,
    }
}

#[must_use]
pub fn visible_prefix(streamed: &str) -> &str {
    streamed
        .rfind(MARKER_OPEN)
        .map_or(streamed, |start| streamed[..start].trim_end())
}
