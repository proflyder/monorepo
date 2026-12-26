use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};

use crate::activation::{shared_units, written};
use crate::agent::Agent;
use crate::agents::Agents;
use crate::bundle::contents;
use crate::bundle::stage::{Source, complete, stage};
use crate::config::NodeConfig;
use crate::health::Health;
use crate::instance::Instance;
use crate::layout::{CONFIG, CURRENT, CURRENT_ADMIN, Root, UNITS, VERSIONS};
use crate::provenance::Provenance;
use crate::state::{State, installed_version};
use crate::system::{System, remove_if_present, replace_link};
use crate::version::Version;

#[derive(Clone, Copy, Debug, Default)]
pub struct UpdateOptions {
    pub force: bool,
    pub allow_downgrade: bool,
    pub drill: bool,
}

pub struct Lifecycle<'a> {
    pub root: &'a Root,
    pub system: &'a dyn System,
    pub agents: &'a dyn Agents,
    pub health: &'a dyn Health,
}

impl Lifecycle<'_> {
    pub fn install(
        &self,
        source: &Source<'_>,
        downloads: &Path,
        provenance: &dyn Provenance,
    ) -> anyhow::Result<(Version, String)> {
        ensure!(
            installed_version(self.root)?.is_none(),
            "a version is already installed: use update"
        );
        let agents = self.config()?.agents;
        let version = stage(self.root, source, downloads, provenance, &agents)?;
        State::default().save(self.root)?;
        self.switch(version)?;
        Ok((version, self.apply()?))
    }

    pub fn apply(&self) -> anyhow::Result<String> {
        let agents = self.usable_config()?.agents;
        let installed = self.root.path(CURRENT);
        contents::require_installed(&installed, &agents)?;
        let created = self.activate()?;
        self.stop()?;
        self.start()?;
        self.health.check(&State::load(self.root)?.enabled())?;
        contents::remove_others(&installed, &agents)?;
        Ok(created)
    }

    pub fn update(
        &self,
        source: &Source<'_>,
        downloads: &Path,
        provenance: &dyn Provenance,
        options: UpdateOptions,
    ) -> anyhow::Result<Version> {
        let current = self.current()?;
        let wanted = source.version()?;
        let agents = self.usable_config()?.agents;
        if wanted == current {
            self.complete(source, downloads, provenance, options, &agents)?;
            return Ok(current);
        }
        ensure!(
            wanted > current || options.allow_downgrade,
            "version {wanted} is older than {current}"
        );
        contents::require_installed(&self.root.path(CURRENT), &agents)?;
        self.refuse_running_agents(options.force)?;
        let state = State::load(self.root)?;
        stage(self.root, source, downloads, provenance, &agents)?;

        let copied = self.stop().and_then(|()| self.databases("backup", current));
        if let Err(error) = copied {
            self.start()
                .context("the update did not begin and the old version did not start")?;
            self.remove_version(wanted)?;
            return Err(error.context("the update did not begin"));
        }
        if let Err(error) = self.try_out(wanted, current, &state, options.drill) {
            self.return_to(current, &state).with_context(|| {
                format!("the update failed ({error:#}) and version {current} did not come back")
            })?;
            self.remove_version(wanted)?;
            return Err(error.context(format!("version {current} is back")));
        }
        self.prune(wanted, current)?;
        Ok(wanted)
    }

    pub fn rollback(&self, force: bool) -> anyhow::Result<Version> {
        let state = State::load(self.root)?;
        let previous = state
            .previous
            .context("there is no previous version to return to")?;
        ensure!(
            self.version_exists(previous),
            "version {previous} is no longer on this node"
        );
        let missing =
            contents::lacking(&self.version_path(previous), &self.usable_config()?.agents)?;
        ensure!(
            missing.is_empty(),
            "version {previous} has no {}: take the agent out of `agents` in node.json to return to it",
            missing.join(", ")
        );
        self.refuse_running_agents(force)?;
        self.return_to(
            previous,
            &State {
                previous: None,
                ..state
            },
        )?;
        Ok(previous)
    }

    pub fn set_assistant(&self, enabled: bool) -> anyhow::Result<()> {
        if enabled {
            let config = self.config()?;
            config.allow_assistant()?;
            contents::require_installed(&self.root.path(CURRENT), &config.agents)?;
        }
        let mut state = State::load(self.root)?;
        state.assistant_enabled = enabled;
        state.save(self.root)?;
        if enabled {
            self.activate()?;
            self.start()?;
            return self.health.check(&state.enabled());
        }
        let disabled = self
            .system
            .run(
                "systemctl",
                &["disable", "--quiet", "node-assistant.target"],
            )
            .context("cannot disable the assistant");
        self.stop_units(|unit| unit.contains("-assistant"))?;
        disabled?;
        self.activate()
            .context("the assistant is stopped, but the configuration was not applied")?;
        Ok(())
    }

    pub fn stop(&self) -> anyhow::Result<()> {
        self.stop_units(|unit| unit != "node-firewall.service")
    }

    pub fn current(&self) -> anyhow::Result<Version> {
        installed_version(self.root)?.context("nothing is installed")
    }

    pub fn refuse_running_agents(&self, force: bool) -> anyhow::Result<()> {
        if force {
            return Ok(());
        }
        match self.agents.running(&Instance::ALL)? {
            0 => Ok(()),
            count => bail!("{count} agents are running: wait for them or use --force"),
        }
    }

    fn config(&self) -> anyhow::Result<NodeConfig> {
        NodeConfig::load(&self.root.path(CONFIG))
    }

    fn usable_config(&self) -> anyhow::Result<NodeConfig> {
        let config = self.config()?;
        if State::load(self.root)?.assistant_enabled {
            config.allow_assistant()?;
        }
        Ok(config)
    }

    fn complete(
        &self,
        source: &Source<'_>,
        downloads: &Path,
        provenance: &dyn Provenance,
        options: UpdateOptions,
        agents: &[Agent],
    ) -> anyhow::Result<()> {
        ensure!(
            !contents::lacking(&self.root.path(CURRENT), agents)?.is_empty(),
            "this version is already installed"
        );
        ensure!(!options.drill, "a drill needs a bundle of another version");
        self.refuse_running_agents(options.force)?;
        complete(self.root, source, downloads, provenance, agents)?;
        self.apply()
            .context("the missing programs are in place, but the configuration was not applied")?;
        Ok(())
    }

    fn try_out(
        &self,
        wanted: Version,
        current: Version,
        state: &State,
        drill: bool,
    ) -> anyhow::Result<()> {
        self.replace_with(wanted, current, state)?;
        ensure!(!drill, "drill: a failure was requested");
        Ok(())
    }

    fn replace_with(&self, wanted: Version, current: Version, state: &State) -> anyhow::Result<()> {
        State {
            previous: Some(current),
            ..state.clone()
        }
        .save(self.root)?;
        self.switch(wanted)?;
        self.activate()?;
        self.start()?;
        self.health.check(&state.enabled())
    }

    fn return_to(&self, version: Version, state: &State) -> anyhow::Result<()> {
        self.stop()?;
        self.switch(version)?;
        self.databases("restore", version)?;
        state.save(self.root)?;
        self.activate()?;
        self.start()?;
        self.health.check(&state.enabled())
    }

    fn switch(&self, version: Version) -> anyhow::Result<()> {
        replace_link(&self.root.path(CURRENT), &format!("versions/{version}"))
            .context("cannot switch the current version")
    }

    fn activate(&self) -> anyhow::Result<String> {
        self.system
            .run(CURRENT_ADMIN, &["activate"])
            .context("cannot apply the configuration")
    }

    fn start(&self) -> anyhow::Result<()> {
        let config = self.config()?;
        self.system
            .run("systemctl", &["restart", "node-firewall.service"])?;
        let targets: Vec<_> = State::load(self.root)?
            .enabled()
            .into_iter()
            .map(Instance::target)
            .collect();
        let mut arguments = vec!["start"];
        arguments.extend(shared_units(&config));
        arguments.extend(targets.iter().map(String::as_str));
        self.system.run("systemctl", &arguments)?;
        Ok(())
    }

    fn stop_units(&self, chosen: impl Fn(&str) -> bool) -> anyhow::Result<()> {
        let files = written(self.root)?;
        let units: Vec<_> = files
            .iter()
            .filter_map(|path| path.strip_prefix(UNITS)?.strip_prefix('/'))
            .filter(|unit| unit.starts_with("node-") && chosen(unit))
            .map(|unit| unit.replace("@.", "@*."))
            .collect();
        if units.is_empty() {
            return Ok(());
        }
        let mut arguments = vec!["stop"];
        arguments.extend(units.iter().map(String::as_str));
        self.system.run("systemctl", &arguments)?;
        Ok(())
    }

    fn databases(&self, action: &str, version: Version) -> anyhow::Result<()> {
        let version = version.to_string();
        for instance in Instance::ALL {
            self.system
                .run(
                    "runuser",
                    &[
                        "-u",
                        instance.user(),
                        "--",
                        CURRENT_ADMIN,
                        "database",
                        action,
                        "--directory",
                        &instance.directory(),
                        "--version",
                        &version,
                    ],
                )
                .with_context(|| format!("database {action} of {instance} failed"))?;
        }
        Ok(())
    }

    fn version_exists(&self, version: Version) -> bool {
        self.version_path(version).is_dir()
    }

    fn version_path(&self, version: Version) -> PathBuf {
        self.root.path(&format!("{VERSIONS}/{version}"))
    }

    fn remove_version(&self, version: Version) -> anyhow::Result<()> {
        remove_if_present(&self.version_path(version))
            .with_context(|| format!("cannot remove version {version}"))
    }

    fn prune(&self, current: Version, previous: Version) -> anyhow::Result<()> {
        for entry in std::fs::read_dir(self.root.path(VERSIONS))? {
            let entry = entry?;
            let kept = [current, previous]
                .iter()
                .any(|version| entry.file_name() == version.to_string().as_str());
            if !kept {
                remove_if_present(&entry.path())?;
            }
        }
        self.databases("prune", previous)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::bundle::pack::tests::Workshop;
    use crate::bundle::stage::tests::{FakeProvenance, signed};
    use crate::config::tests::EXAMPLE;
    use crate::layout::{FILES, STATE_DIRECTORY};
    use crate::system::tests::FakeSystem;

    struct FakeAgents(usize);

    impl Agents for FakeAgents {
        fn running(&self, _: &[Instance]) -> anyhow::Result<usize> {
            Ok(self.0)
        }
    }

    #[derive(Default)]
    struct FakeHealth {
        failures: RefCell<usize>,
        checked: RefCell<Vec<Vec<Instance>>>,
    }

    impl Health for FakeHealth {
        fn check(&self, instances: &[Instance]) -> anyhow::Result<()> {
            self.checked.borrow_mut().push(instances.to_vec());
            let mut failures = self.failures.borrow_mut();
            if *failures > 0 {
                *failures -= 1;
                bail!("unhealthy");
            }
            Ok(())
        }
    }

    struct Node {
        _directory: tempfile::TempDir,
        root: Root,
        workshop: Workshop,
        system: FakeSystem,
        agents: FakeAgents,
        health: FakeHealth,
    }

    impl Node {
        fn new() -> Self {
            let directory = tempfile::tempdir().expect("directory");
            let root = Root::at(directory.path());
            for path in ["/etc/node", STATE_DIRECTORY] {
                std::fs::create_dir_all(root.path(path)).expect("create");
            }
            std::fs::write(root.path(CONFIG), EXAMPLE).expect("config");
            let units = [
                "node-firewall.service",
                "node-t3-owner.service",
                "node-t3-assistant.service",
                "node-pairing-assistant@.service",
                "user@980.service",
            ]
            .map(|unit| format!("{UNITS}/{unit}"));
            std::fs::write(root.path(FILES), serde_json::to_vec(&units).expect("list"))
                .expect("files");
            Self {
                _directory: directory,
                root,
                workshop: Workshop::new(),
                system: FakeSystem::default(),
                agents: FakeAgents(0),
                health: FakeHealth::default(),
            }
        }

        fn installed(version: &str) -> Self {
            let node = Self::new();
            let (bundle, attestation) = node.bundle(version);
            node.lifecycle()
                .install(
                    &Source {
                        bundle: &bundle,
                        attestation: &attestation,
                    },
                    &node.workshop.downloads(),
                    &FakeProvenance { accepts: true },
                )
                .expect("install");
            node.system.calls.borrow_mut().clear();
            node.health.checked.borrow_mut().clear();
            node
        }

        fn lifecycle(&self) -> Lifecycle<'_> {
            Lifecycle {
                root: &self.root,
                system: &self.system,
                agents: &self.agents,
                health: &self.health,
            }
        }

        fn bundle(&self, version: &str) -> (PathBuf, PathBuf) {
            let bundle = self.workshop.pack(version).expect("pack");
            let attestation = signed(&bundle);
            (bundle, attestation)
        }

        fn update(&self, version: &str, options: UpdateOptions) -> anyhow::Result<Version> {
            self.update_signed(version, options, true)
        }

        fn update_signed(
            &self,
            version: &str,
            options: UpdateOptions,
            accepts: bool,
        ) -> anyhow::Result<Version> {
            let (bundle, attestation) = self.bundle(version);
            let source = Source {
                bundle: &bundle,
                attestation: &attestation,
            };
            self.lifecycle().update(
                &source,
                &self.workshop.downloads(),
                &FakeProvenance { accepts },
                options,
            )
        }

        fn allow_assistant(&self) {
            let mut config: serde_json::Value = serde_json::from_slice(EXAMPLE).expect("config");
            config["assistant"]["targets"] = serde_json::json!({"home": {}});
            std::fs::write(self.root.path(CONFIG), config.to_string()).expect("write");
        }

        fn choose(&self, agents: &[&str]) {
            let mut config: serde_json::Value = serde_json::from_slice(EXAMPLE).expect("config");
            config["agents"] = agents.into();
            std::fs::write(self.root.path(CONFIG), config.to_string()).expect("write");
        }

        fn has(&self, version: &str, program: &str) -> bool {
            self.root
                .path(&format!("{VERSIONS}/{version}/bin/{program}"))
                .exists()
        }

        fn current(&self) -> String {
            self.lifecycle().current().expect("current").to_string()
        }

        fn versions(&self) -> Vec<String> {
            let mut names: Vec<_> = std::fs::read_dir(self.root.path(VERSIONS))
                .expect("list")
                .map(|entry| {
                    entry
                        .expect("entry")
                        .file_name()
                        .into_string()
                        .expect("name")
                })
                .collect();
            names.sort();
            names
        }
    }

    #[test]
    fn an_update_copies_the_database_while_the_app_is_stopped() {
        let node = Node::installed("0.1.0");
        node.update("0.1.1", UpdateOptions::default())
            .expect("update");
        assert_eq!(node.current(), "0.1.1");
        let system = &node.system;
        let stop = system.position("systemctl stop");
        let copy = system.position("node-agent -- /opt/node/current/bin/node-admin database backup --directory /srv/node/owner --version 0.1.0");
        let activate = system.position("node-admin activate");
        let start = system.position("systemctl start");
        assert!(stop < copy && copy < activate && activate < start);
        assert!(system.called("node-t3-owner.service"));
        assert!(!system.called("stop node-firewall.service"));
        assert!(!system.called("user@"));
        assert_eq!(*node.health.checked.borrow(), [vec![Instance::Owner]]);
    }

    #[test]
    fn a_failed_health_check_brings_back_version_database_and_state() {
        let node = Node::installed("0.1.0");
        *node.health.failures.borrow_mut() = 1;
        let error = node
            .update("0.1.1", UpdateOptions::default())
            .expect_err("unhealthy");
        assert!(format!("{error:#}").contains("version 0.1.0 is back"));
        assert_eq!(node.current(), "0.1.0");
        assert_eq!(node.versions(), ["0.1.0"]);
        assert!(
            node.system
                .called("database restore --directory /srv/node/owner --version 0.1.0")
        );
        assert_eq!(State::load(&node.root).expect("state"), State::default());
    }

    #[test]
    fn a_drill_returns_to_the_old_version_whatever_fails_first() {
        let options = UpdateOptions {
            drill: true,
            ..UpdateOptions::default()
        };
        for failures in [0, 1] {
            let node = Node::installed("0.1.0");
            *node.health.failures.borrow_mut() = failures;
            let error = node.update("0.1.1", options).expect_err("drill");
            assert!(format!("{error:#}").contains("version 0.1.0 is back"));
            assert_eq!(node.versions(), ["0.1.0"]);
        }
    }

    #[test]
    fn a_failure_of_every_later_step_brings_the_old_version_back() {
        for step in ["node-admin activate", "systemctl start"] {
            let node = Node::installed("0.1.0");
            node.system.failing.borrow_mut().push(step.to_owned());
            let error = node
                .update("0.1.1", UpdateOptions::default())
                .expect_err("failure");
            assert!(format!("{error:#}").contains("did not come back"));
            assert_eq!(node.current(), "0.1.0", "{step}");
        }
    }

    #[test]
    fn without_a_database_copy_nothing_is_switched() {
        let node = Node::installed("0.1.0");
        node.system
            .failing
            .borrow_mut()
            .push("database backup".to_owned());
        assert!(node.update("0.1.1", UpdateOptions::default()).is_err());
        assert_eq!(node.current(), "0.1.0");
        assert_eq!(node.versions(), ["0.1.0"]);
        assert!(!node.system.called("activate"));
        assert!(node.system.called("systemctl start"));
    }

    #[test]
    fn a_refused_update_touches_no_service() {
        let refused = |node: &Node, version, options, accepts| {
            assert!(node.update_signed(version, options, accepts).is_err());
            assert_eq!(node.current(), "0.2.0");
            assert_eq!(node.versions(), ["0.2.0"]);
            assert!(node.system.calls.borrow().is_empty());
        };
        let mut node = Node::installed("0.2.0");
        refused(&node, "0.1.9", UpdateOptions::default(), true);
        refused(&node, "0.2.0", UpdateOptions::default(), true);
        refused(&node, "0.2.1", UpdateOptions::default(), false);
        node.agents = FakeAgents(1);
        refused(&node, "0.2.1", UpdateOptions::default(), true);
    }

    #[test]
    fn explicit_options_allow_a_downgrade_and_running_agents() {
        let mut node = Node::installed("0.2.0");
        node.agents = FakeAgents(1);
        let options = UpdateOptions {
            force: true,
            allow_downgrade: true,
            drill: false,
        };
        node.update("0.1.9", options).expect("downgrade");
        assert_eq!(node.current(), "0.1.9");
    }

    #[test]
    fn only_two_versions_stay_and_rollback_works_once() {
        let node = Node::installed("0.1.0");
        for version in ["0.1.1", "0.1.2"] {
            node.update(version, UpdateOptions::default())
                .expect("update");
        }
        assert_eq!(node.versions(), ["0.1.1", "0.1.2"]);
        node.system.calls.borrow_mut().clear();
        node.lifecycle().rollback(false).expect("rollback");
        assert_eq!(node.current(), "0.1.1");
        assert!(
            node.system
                .called("database restore --directory /srv/node/assistant --version 0.1.1")
        );
        assert!(node.lifecycle().rollback(false).is_err());
    }

    #[test]
    fn the_assistant_runs_only_after_an_explicit_step() {
        let node = Node::installed("0.1.0");
        let error = node
            .lifecycle()
            .set_assistant(true)
            .expect_err("no targets");
        assert!(error.to_string().contains("assistant.targets"));
        assert_eq!(State::load(&node.root).expect("state"), State::default());
        assert!(node.system.calls.borrow().is_empty());
        node.allow_assistant();
        node.lifecycle().set_assistant(true).expect("enable");
        assert!(
            node.system
                .called("node-owner.target node-assistant.target")
        );
        assert_eq!(node.health.checked.borrow()[0], Instance::ALL);
        node.system.calls.borrow_mut().clear();
        node.lifecycle().set_assistant(false).expect("disable");
        assert_eq!(
            *node.system.calls.borrow(),
            [
                "systemctl disable --quiet node-assistant.target",
                "systemctl stop node-pairing-assistant@*.service node-t3-assistant.service",
                "/opt/node/current/bin/node-admin activate"
            ]
        );
    }

    #[test]
    fn the_assistant_stops_even_when_another_step_fails() {
        for step in ["node-admin activate", "systemctl disable"] {
            let node = Node::installed("0.1.0");
            node.allow_assistant();
            node.lifecycle().set_assistant(true).expect("enable");
            node.system.calls.borrow_mut().clear();
            node.system.failing.borrow_mut().push(step.to_owned());
            assert!(node.lifecycle().set_assistant(false).is_err(), "{step}");
            assert!(node.system.called(
                "systemctl stop node-pairing-assistant@*.service node-t3-assistant.service"
            ));
            let state = State::load(&node.root).expect("state");
            assert!(!state.assistant_enabled);
        }
    }

    #[test]
    fn an_agent_that_is_no_longer_chosen_is_removed_after_the_check() {
        let node = Node::installed("0.1.0");
        node.choose(&["codex"]);
        *node.health.failures.borrow_mut() = 1;
        assert!(node.lifecycle().apply().is_err());
        assert!(node.has("0.1.0", "claude"));
        node.lifecycle().apply().expect("apply");
        assert!(!node.has("0.1.0", "claude"));
        assert!(node.has("0.1.0", "codex") && node.has("0.1.0", "codex-code-mode-host"));
    }

    #[test]
    fn an_added_agent_needs_its_programs_before_it_is_applied() {
        let node = Node::installed("0.1.0");
        node.choose(&["codex"]);
        node.lifecycle().apply().expect("apply");
        node.choose(&["claude", "codex"]);
        node.system.calls.borrow_mut().clear();
        let refused = |result: anyhow::Result<String>| {
            let error = result.expect_err("incomplete").to_string();
            assert!(
                error.contains("no bin/claude") && error.contains("node-admin update"),
                "{error}"
            );
            assert!(node.system.calls.borrow().is_empty());
        };
        refused(node.lifecycle().apply());
        refused(
            node.update("0.1.1", UpdateOptions::default())
                .map(|_| String::new()),
        );
        let drill = UpdateOptions {
            drill: true,
            ..UpdateOptions::default()
        };
        assert!(node.update("0.1.0", drill).is_err());
        assert!(
            node.update_signed("0.1.0", UpdateOptions::default(), false)
                .is_err()
        );
        assert!(!node.has("0.1.0", "claude"));
        node.update("0.1.0", UpdateOptions::default())
            .expect("complete");
        assert!(node.has("0.1.0", "claude"));
        assert!(node.system.called("node-admin activate"));
        assert!(!node.system.called("database"));
        assert_eq!(node.versions(), ["0.1.0"]);
        assert!(node.update("0.1.0", UpdateOptions::default()).is_err());
    }

    #[test]
    fn an_enabled_assistant_without_its_agent_stops_nothing() {
        let node = Node::installed("0.1.0");
        node.update("0.1.1", UpdateOptions::default())
            .expect("update");
        node.allow_assistant();
        node.lifecycle().set_assistant(true).expect("enable");
        node.choose(&["codex"]);
        node.system.calls.borrow_mut().clear();
        for result in [
            node.lifecycle().apply().map(|_| ()),
            node.update("0.1.2", UpdateOptions::default()).map(|_| ()),
            node.lifecycle().rollback(false).map(|_| ()),
        ] {
            let error = result.expect_err("no agent").to_string();
            assert!(error.contains("node-admin assistant disable"), "{error}");
        }
        assert!(node.system.calls.borrow().is_empty());
        node.lifecycle().set_assistant(false).expect("disable");
        node.lifecycle().apply().expect("apply");
    }

    #[test]
    fn a_return_to_a_version_without_a_chosen_agent_stops_nothing() {
        let node = Node::installed("0.1.0");
        node.choose(&["codex"]);
        node.lifecycle().apply().expect("apply");
        node.update("0.1.1", UpdateOptions::default())
            .expect("update");
        node.choose(&["claude", "codex"]);
        node.update("0.1.1", UpdateOptions::default())
            .expect("complete");
        node.system.calls.borrow_mut().clear();
        let error = node.lifecycle().rollback(false).expect_err("incomplete");
        assert!(
            error.to_string().contains("0.1.0 has no bin/claude"),
            "{error}"
        );
        assert!(node.system.calls.borrow().is_empty());
        node.choose(&["codex"]);
        node.lifecycle().rollback(false).expect("rollback");
        assert_eq!(node.current(), "0.1.0");
    }

    #[test]
    fn a_node_is_installed_once() {
        let node = Node::installed("0.1.0");
        let (bundle, attestation) = node.bundle("0.1.1");
        let source = Source {
            bundle: &bundle,
            attestation: &attestation,
        };
        let provenance = FakeProvenance { accepts: true };
        assert!(
            node.lifecycle()
                .install(&source, &node.workshop.downloads(), &provenance)
                .is_err()
        );
        assert_eq!(node.current(), "0.1.0");
    }
}
