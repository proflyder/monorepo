use std::fmt;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
}

impl fmt::Display for Agent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

impl Agent {
    pub const ALL: [Self; 2] = [Self::Claude, Self::Codex];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    #[must_use]
    pub const fn driver(self) -> &'static str {
        match self {
            Self::Claude => "claudeAgent",
            Self::Codex => "codex",
        }
    }

    #[must_use]
    pub const fn components(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &["claude"],
            Self::Codex => &["codex", "codexcodemodehost"],
        }
    }

    #[must_use]
    pub fn program(self) -> String {
        format!("bin/{self}")
    }

    #[must_use]
    pub fn owner_of(component: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|agent| agent.components().contains(&component))
    }

    #[must_use]
    pub fn every() -> Vec<Self> {
        Self::ALL.to_vec()
    }
}

#[must_use]
pub fn names(agents: &[Agent]) -> String {
    let names: Vec<_> = agents.iter().map(|agent| agent.name()).collect();
    names.join(", ")
}
