use std::path::{Path, PathBuf};

pub const PREFIX: &str = "/opt/node";
pub const VERSIONS: &str = "/opt/node/versions";
pub const CURRENT: &str = "/opt/node/current";
pub const CURRENT_ADMIN: &str = "/opt/node/current/bin/node-admin";
pub const CONFIG_DIRECTORY: &str = "/etc/node";
pub const CONFIG: &str = "/etc/node/node.json";
pub const CREDENTIALS: &str = "/etc/node/credentials";
pub const STATE_DIRECTORY: &str = "/var/lib/node";
pub const STATE: &str = "/var/lib/node/state.json";
pub const FILES: &str = "/var/lib/node/files.json";
pub const LOCK: &str = "/var/lib/node/lock";
pub const INCOMING: &str = "/var/lib/node/incoming";
pub const UNITS: &str = "/etc/systemd/system";
pub const SYSUSERS: &str = "/etc/sysusers.d/node.conf";
pub const TMPFILES: &str = "/etc/tmpfiles.d/node.conf";
pub const FIREWALL: &str = "/etc/node/firewall.nft";
pub const PASSWD: &str = "/etc/passwd";
pub const GROUP: &str = "/etc/group";
pub const GUARD_BINARY: &str = "/opt/node/current/bin/hub-guard";
pub const GUARD_CONFIG: &str = "/etc/node/guard/guard.json";
pub const GUARD_STATE: &str = "/var/lib/node-guard";
pub const GUARD_KEY: &str = "/var/lib/node-guard/node.key";
pub const GUARD_USER: &str = "node-guard";
pub const GUARD_GROUP: &str = "node-guard";
pub const ATTESTATION_DIRECTORY: &str = "/var/lib/hub-guard-attestation";
pub const REVOCATIONS: &str = "/var/lib/hub-guard-attestation/revocations.json";
pub const REVOCATIONS_DOWNLOAD: &str = "/var/lib/node/revocations.download";
pub const GITCRED_SOCKET: &str = "/run/node/gitcred.sock";
pub const T3_PORT: u16 = 3773;
pub const ACCOUNTS: &[&str] = &[
    "node-guard",
    "node-agent",
    "node-assistant",
    "node-egress",
    "node-gitcred",
    "node-door",
];
pub const PROGRAM_DIRECTORIES: &[&str] = &["/opt/node/current/bin", "/opt/node/current/t3"];

#[derive(Clone, Debug)]
pub struct Root(PathBuf);

impl Root {
    #[must_use]
    pub fn system() -> Self {
        Self(PathBuf::from("/"))
    }

    #[must_use]
    pub fn at(directory: &Path) -> Self {
        Self(directory.to_owned())
    }

    #[must_use]
    pub fn path(&self, absolute: &str) -> PathBuf {
        self.0.join(absolute.trim_start_matches('/'))
    }
}
