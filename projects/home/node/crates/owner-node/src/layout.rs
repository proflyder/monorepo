use node_release::revocations::Places;

pub use crate::system::layout::{
    ADAPTER_PROGRAM, COMMAND, GUARD_PROGRAM, MACHINE, NAME, PRODUCT, PROGRAM, SUPERVISOR_PROCESS,
    T3_POLICY, T3_PROGRAM, installed,
};

pub const FOLDER: &str = "AgentHub";
pub const VERSIONS: &str = "/versions";
pub const CURRENT: &str = "/current";
pub const CONFIG: &str = "/node.json";
pub const STATE_DIRECTORY: &str = "/state";
pub const STATE: &str = "/state/state.json";
pub const LOCK: &str = "/state/lock";
pub const SUPERVISOR_LOCK: &str = "/state/supervisor.lock";
pub const RECORD: &str = "/state/processes.json";
pub const GUARD_DIRECTORY: &str = "/guard";
pub const GUARD_CONFIG: &str = "/guard/guard.json";
pub const REVOCATIONS: &str = "/guard/revocations.json";
pub const REVOCATIONS_LOCK: &str = "/state/revocations.lock";
pub const GUARD_STATE: &str = "/guard/state";
pub const GUARD_KEY: &str = "/guard/state/node.key";
pub const JOIN_TOKEN: &str = "/guard/state/join-token";
pub const SOCKETS: &str = "/run";
pub const CONTROL_SOCKET: &str = "/run/control.sock";
pub const PAIRING_SOCKET: &str = "/run/pairing.sock";
pub const ADAPTERS: &str = "/run/adapters";
pub const SIGNALS_SOCKET: &str = "/run/adapters/t3-owner.signals.sock";
pub const T3_HOME: &str = "/t3";
pub const T3_DATA: &str = "/t3/userdata";
pub const T3_SETTINGS: &str = "/t3/userdata/settings.json";
pub const T3_DATABASE: &str = "/t3/userdata/statev2.sqlite";
pub const T3_WORKTREES: &str = "/t3/worktrees";
pub const ADAPTER_STATE: &str = "/adapter";
pub const BACKUPS: &str = "/backups";
pub const THREAD_BACKUP: &str = "/thread-backup";
pub const THREAD_BACKUP_SWITCH: &str = "/thread-backup/on";
pub const INCOMING: &str = "/state/incoming";
pub const LOGS: &str = "/logs";
pub const TEMPORARY: &str = "/tmp";
pub const APP: &str = "t3-owner";
pub const ASSISTANT_APP: &str = "t3-assistant";
pub const ASSISTANT_DIRECTORY: &str = "/assistant";
pub const ASSISTANT_SWITCH: &str = "/assistant/switch";
pub const TARGETS: &str = "/assistant/targets.json";
pub const TASKS_STATE: &str = "/assistant/adapter";
pub const TASKS_PAIRING_SOCKET: &str = "/run/tasks-pairing.sock";
pub const TASKS_SOCKET: &str = "/run/adapters/t3-assistant.tasks.sock";

pub const REVOCATION_PLACES: Places = Places {
    directory: GUARD_DIRECTORY,
    list: REVOCATIONS,
    download: "/state/revocations.download",
};
