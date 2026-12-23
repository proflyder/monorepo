use serde::{Deserialize, Serialize};

pub const MAX_SUGGESTIONS: usize = 3;
pub const MAX_SUGGESTION_CHARS: usize = 40;
pub const MARKER_OPEN: &str = "[[suggest:";
pub const MARKER_CLOSE: &str = "]]";
pub const MARKER_SEPARATOR: char = '|';
pub const LABEL_SEPARATOR: &str = "=>";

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
    pub fn of_text(raw: &str) -> Option<Self> {
        let (label, text) = raw
            .split_once(LABEL_SEPARATOR)
            .map_or((raw.trim(), raw.trim()), |(label, text)| {
                (label.trim(), text.trim())
            });
        let fits = |value: &str| !value.is_empty() && value.chars().count() <= MAX_SUGGESTION_CHARS;
        let human = !label.starts_with('/');
        (fits(label) && fits(text) && human).then(|| Self::new(label, text))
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
    if let Some(start) = streamed.rfind(MARKER_OPEN) {
        return &streamed[..start];
    }
    (1..MARKER_OPEN.len())
        .rev()
        .find_map(|length| streamed.strip_suffix(&MARKER_OPEN[..length]))
        .unwrap_or(streamed)
}
