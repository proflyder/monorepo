use std::fmt;

use home_secret::Token;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

const MAX_ID_CHARS: usize = 512;

macro_rules! identifier {
    ($name:ident) => {
        #[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            #[must_use]
            pub fn parse(text: &str) -> Option<Self> {
                let printable = text.bytes().all(|byte| byte.is_ascii_graphic());
                (!text.is_empty() && text.len() <= MAX_ID_CHARS && printable)
                    .then(|| Self(text.to_owned()))
            }

            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(concat!(stringify!($name), "(***)"))
            }
        }
    };
}

identifier!(ThreadId);
identifier!(ProjectId);
identifier!(RequestId);
identifier!(EventId);
identifier!(RunId);

#[derive(Clone, Debug)]
pub struct AccessToken {
    pub secret: Token,
    pub session: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Prompt(String);

impl Prompt {
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        (!text.is_empty()).then(|| Self(text.to_owned()))
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Prompt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Prompt(***)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Answer {
    pub text: String,
    pub truncated: bool,
}

impl fmt::Debug for Answer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Answer(***)")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    ApprovalRequired,
    AutoAcceptEdits,
    Auto,
}

impl Mode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ApprovalRequired => "approval-required",
            Self::AutoAcceptEdits => "auto-accept-edits",
            Self::Auto => "auto",
        }
    }
}

impl Serialize for ProjectId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ProjectId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom("not a project id"))
    }
}

#[derive(Clone, Debug)]
pub struct Launch {
    pub project: ProjectId,
    pub title: Prompt,
    pub provider: String,
    pub model: String,
    pub effort: Option<(String, String)>,
    pub mode: Mode,
    pub own_worktree: bool,
    pub prompt: Prompt,
    pub request: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub project: ProjectId,
    pub mode: Option<Mode>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub title: String,
    pub folder: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Topic {
    RunSettled,
    NeedsInput,
    InputResolved,
}

impl Topic {
    pub const ALL: [Self; 3] = [Self::RunSettled, Self::NeedsInput, Self::InputResolved];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RunSettled => "thread.run_settled",
            Self::NeedsInput => "thread.needs_input",
            Self::InputResolved => "thread.input_resolved",
        }
    }

    #[must_use]
    pub const fn includes_children(self) -> bool {
        !matches!(self, Self::RunSettled)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitKind {
    Approval,
    Question,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Detail {
    Completed,
    Failed,
    Ended,
    Waits { request: RequestId, kind: WaitKind },
    Resolved { request: RequestId },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Milestone {
    pub id: EventId,
    pub thread: ThreadId,
    pub run: Option<RunId>,
    pub occurred_at_ms: i64,
    pub detail: Detail,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeedItem {
    Opened {
        cursor: Option<String>,
        truncated: bool,
    },
    Milestone {
        cursor: Option<String>,
        milestone: Milestone,
    },
    Position {
        cursor: Option<String>,
    },
    Unreadable {
        cursor: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Running,
    Finished,
    Failed,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadState {
    pub activity: Activity,
    pub waits: Option<WaitKind>,
    pub updated_at_ms: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_never_shows_values() {
        let launch = Launch {
            project: ProjectId::parse("canary").expect("project"),
            title: Prompt::new("canary").expect("title"),
            provider: String::new(),
            model: String::new(),
            effort: None,
            mode: Mode::Auto,
            own_worktree: true,
            prompt: Prompt::new("canary").expect("prompt"),
            request: String::new(),
        };
        let answer = Answer {
            text: "canary".to_owned(),
            truncated: false,
        };
        let shown = format!("{launch:?}{answer:?}{:?}", ThreadId::parse("canary"));
        assert!(!shown.contains("canary"), "{shown}");
    }

    #[test]
    fn identifiers_are_short_printable_ascii() {
        assert!(ThreadId::parse("mcp:launch:00ff").is_some());
        for text in ["", "two words", "line\nbreak", "\u{442}"] {
            assert!(ThreadId::parse(text).is_none(), "{text:?}");
        }
        assert!(ThreadId::parse(&"a".repeat(MAX_ID_CHARS + 1)).is_none());
    }

    #[test]
    fn full_access_is_not_a_mode() {
        assert!(serde_json::from_str::<Mode>("\"auto\"").is_ok());
        assert!(serde_json::from_str::<Mode>("\"full-access\"").is_err());
    }
}
