use node_release::bundle::Product;
use node_release::revocations::Places;

pub const DAEMONS: &str = "/Library/LaunchDaemons";
pub const AGENTS: &str = "/Library/LaunchAgents";
pub const PREFIX: &str = "/Library/AgentNode";
pub const VERSIONS: &str = "/Library/AgentNode/versions";
pub const CURRENT: &str = "/Library/AgentNode/current";
pub const CURRENT_ADMIN: &str = "/Library/AgentNode/current/bin/mac-node";
pub const GUARD_PROGRAM: &str = "/Library/AgentNode/current/bin/hub-guard";
pub const ADAPTER_PROGRAM: &str = "/Library/AgentNode/current/bin/t3-adapter";
pub const T3_PROGRAM: &str = "/Library/AgentNode/current/t3/t3";
pub const CONFIG: &str = "/Library/AgentNode/node.json";
pub const STATE_DIRECTORY: &str = "/Library/AgentNode/state";
pub const STATE: &str = "/Library/AgentNode/state/state.json";
pub const LOCK: &str = "/Library/AgentNode/state/lock";
pub const GUARD_DIRECTORY: &str = "/Library/AgentNode/guard";
pub const GUARD_CONFIG: &str = "/Library/AgentNode/guard/guard.json";
pub const GUARD_STATE: &str = "/Library/AgentNode/guard-state";
pub const GUARD_KEY: &str = "/Library/AgentNode/guard-state/node.key";
pub const JOIN_TOKEN: &str = "/Library/AgentNode/guard-state/join-token";
pub const GUARD_LOGS: &str = "/Library/AgentNode/guard-state/log";
pub const ATTESTATION: &str = "/Library/AgentNode/attestation";
pub const REVOCATIONS: &str = "/Library/AgentNode/attestation/revocations.json";
pub const SOCKETS: &str = "/Library/AgentNode/run";
pub const CONTROL_DIRECTORY: &str = "/Library/AgentNode/run/guard";
pub const CONTROL_SOCKET: &str = "/Library/AgentNode/run/guard/control.sock";
pub const ADAPTERS: &str = "/Library/AgentNode/run/adapters";
pub const SIGNALS_SOCKET: &str = "/Library/AgentNode/run/adapters/t3-owner.signals.sock";
pub const PAIRING_SOCKET: &str = "/Library/AgentNode/run/pairing.sock";
pub const SHELL_DIRECTORY: &str = "/Library/AgentNode/shell";
pub const SHELL: &str = "/Library/AgentNode/shell/zsh";
pub const OWNER_DIRECTORY: &str = "/Library/AgentNode/owner";
pub const T3_HOME: &str = "/Library/AgentNode/owner/t3";
pub const T3_DATA: &str = "/Library/AgentNode/owner/t3/userdata";
pub const T3_SETTINGS: &str = "/Library/AgentNode/owner/t3/userdata/settings.json";
pub const T3_WORKTREES: &str = "/Library/AgentNode/owner/t3/worktrees";
pub const ADAPTER_STATE: &str = "/Library/AgentNode/owner/adapter";
pub const BACKUPS: &str = "/Library/AgentNode/owner/backups";
pub const OWNER_LOGS: &str = "/Library/AgentNode/owner/log";
pub const T3_POLICY: &str = "/Library/Application Support/T3Code/policy.json";
pub const APP: &str = "t3-owner";
pub const SYSTEM_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

pub const PRODUCT: Product = Product {
    name: "mac-node-bundle",
    programs: &["mac-node", "hub-guard", "t3-adapter"],
    versions: VERSIONS,
    incoming: "/Library/AgentNode/state/incoming",
};
pub const REVOCATION_PLACES: Places = Places {
    directory: ATTESTATION,
    list: REVOCATIONS,
    download: "/Library/AgentNode/state/revocations.download",
};
