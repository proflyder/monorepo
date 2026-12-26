use std::fmt;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use node_release::agent::Agent;

const HOUR: u64 = 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Instance {
    Owner,
    Assistant,
}

impl fmt::Display for Instance {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

impl Instance {
    pub const ALL: [Self; 2] = [Self::Owner, Self::Assistant];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Assistant => "assistant",
        }
    }

    #[must_use]
    pub const fn user(self) -> &'static str {
        match self {
            Self::Owner => "node-agent",
            Self::Assistant => "node-assistant",
        }
    }

    #[must_use]
    pub const fn memory(self) -> &'static str {
        match self {
            Self::Owner => "6G",
            Self::Assistant => "3G",
        }
    }

    #[must_use]
    pub const fn tasks(self) -> &'static str {
        match self {
            Self::Owner => "2048",
            Self::Assistant => "1024",
        }
    }

    #[must_use]
    pub const fn runtime_mode(self) -> &'static str {
        match self {
            Self::Owner => "auto",
            Self::Assistant => "auto-accept-edits",
        }
    }

    #[must_use]
    pub const fn agents(self) -> &'static [Agent] {
        match self {
            Self::Owner => &[Agent::Claude, Agent::Codex],
            Self::Assistant => &[Agent::Claude],
        }
    }

    #[must_use]
    pub const fn hardening(self) -> &'static str {
        match self {
            Self::Owner => {
                "SystemCallFilter=~@clock @cpu-emulation @module @obsolete @raw-io @reboot @swap\nSystemCallErrorNumber=EPERM"
            }
            Self::Assistant => {
                "RestrictNamespaces=yes\nRestrictSUIDSGID=yes\nSystemCallFilter=@system-service\nSystemCallFilter=~@privileged\nSystemCallErrorNumber=EPERM"
            }
        }
    }

    #[must_use]
    pub const fn adapter_mode(self) -> &'static str {
        match self {
            Self::Owner => "signals",
            Self::Assistant => "tasks",
        }
    }

    #[must_use]
    pub fn terms(self) -> (&'static str, Value) {
        match self {
            Self::Owner => ("max_duration_s", json!({"owner": 8 * HOUR, "viewer": HOUR})),
            Self::Assistant => ("assistant", json!("until_revoked")),
        }
    }

    #[must_use]
    pub const fn adapter_targets(self) -> &'static str {
        match self {
            Self::Owner => "",
            Self::Assistant => "Environment=TARGETS_FILE=/etc/node/adapter/assistant.json\n",
        }
    }

    #[must_use]
    pub const fn pairing_scopes(self) -> &'static str {
        match self {
            Self::Owner => "--scope orchestration:read",
            Self::Assistant => "--scope orchestration:read --scope orchestration:operate",
        }
    }

    #[must_use]
    pub fn target(self) -> String {
        format!("node-{self}.target")
    }

    #[must_use]
    pub fn t3_service(self) -> String {
        format!("node-t3-{self}.service")
    }

    #[must_use]
    pub fn door(self) -> String {
        format!("/run/node/apps/t3-{self}.sock")
    }

    #[must_use]
    pub fn directory(self) -> String {
        format!("/srv/node/{self}")
    }
}
