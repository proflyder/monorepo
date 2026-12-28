use std::path::Path;

use node_release::root::Root;

use crate::assistant::switch::Switch;
use crate::config::NodeConfig;
use crate::files::{FOLDERS, files};
use crate::launch::text;
use crate::layout::{COMMAND, MACHINE, T3_POLICY};
use crate::system::files::{FOLDER_LABEL, label};

const UNLESS: &str = if cfg!(unix) {
    ", unless you use `hub autostart on` later"
} else {
    ""
};

pub fn describe(root: &Root, config: &NodeConfig, t3_policy: bool) -> anyhow::Result<String> {
    let mut lines = vec![
        format!("Node      {}", config.node),
        format!(
            "Runs as   {}, started and stopped by hand",
            config.owner.name
        ),
        format!(
            "Listens   {} (T3 Code, this {MACHINE} only)",
            config.origin()
        ),
        format!("Connects  {} (relay)", config.relay_address),
        format!(
            "Phones    {} (relay address in the QR code)",
            config.client_relay_address
        ),
        "Fetches   android.googleapis.com twice a day while it runs (revoked attestation keys)"
            .to_owned(),
        "Space     about 0.5 GB for each of two versions".to_owned(),
        String::new(),
        "Agents".to_owned(),
    ];
    for (agent, program) in &config.agents {
        lines.push(format!("  {:<8}{}", agent.name(), program.display()));
    }
    lines.push(String::new());
    lines.push(format!("Everything is in {}", root.base().display()));
    for (path, purpose) in FOLDERS {
        lines.push(format!(
            "  {FOLDER_LABEL} {:<18}{purpose}",
            format!("{}/", &path[1..])
        ));
    }
    for entry in files(config, Switch::read(root)?)? {
        lines.push(format!("  {} {}", label(entry.mode), &entry.path[1..]));
    }
    #[cfg(unix)]
    lines.push(format!("  link {:<18}the command", &COMMAND[1..]));
    lines.push(String::new());
    lines.push(
        "Not touched: system settings, network, other folders, logins and settings of the agents"
            .to_owned(),
    );
    lines.push(format!(
        "Not started by itself after a restart of the {MACHINE}{UNLESS}"
    ));
    lines.push(format!("To start  {} start", text(root, COMMAND)));
    lines.push(format!("To remove {} remove", text(root, COMMAND)));
    if t3_policy {
        lines.push(format!(
            "Attention: {T3_POLICY} is a T3 Code policy for the whole machine; it also limits the hub"
        ));
    }
    Ok(lines.join("\n") + "\n")
}

#[must_use]
pub fn has_t3_policy() -> bool {
    Path::new(T3_POLICY).exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::example;

    #[test]
    fn the_plan_names_every_path_and_address() {
        let root = Root::at(&example().owner.home.join("AgentHub"));
        let plan = describe(&root, &example(), true).expect("plan");
        for (path, _) in FOLDERS {
            assert!(plan.contains(&path[1..]), "{path}");
        }
        for entry in files(&example(), Switch::Off).expect("files") {
            assert!(plan.contains(&entry.path[1..]), "{}", entry.path);
        }
        for part in [
            "127.0.0.1:3783",
            "192.0.2.10:7443",
            &format!("{} start", text(&root, COMMAND)),
            "Attention",
        ] {
            assert!(plan.contains(part), "{part}");
        }
    }
}
