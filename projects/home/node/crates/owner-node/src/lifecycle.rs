use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use node_release::bundle::stage::{Source, stage};
use node_release::database::Databases;
use node_release::provenance::Provenance;
use node_release::replacement::{Node, replace};
use node_release::root::Root;
use node_release::system::{System, remove_if_present};
use node_release::version::{Version, keep_only, linked, point_to};

use crate::config::NodeConfig;
use crate::control::Control;
use crate::files::{claim, write};
use crate::layout::{BACKUPS, CONFIG, CURRENT, JOIN_TOKEN, MACHINE, T3_DATA, VERSIONS};
use crate::state::State;

const JOIN_ATTEMPTS: u32 = 60;

#[derive(Clone, Copy, Debug, Default)]
pub struct UpdateOptions {
    pub force: bool,
    pub allow_downgrade: bool,
    pub drill: bool,
}

pub struct Lifecycle<'a> {
    pub root: &'a Root,
    pub system: &'a dyn System,
    pub control: &'a dyn Control,
    pub join_pause: Duration,
}

impl Lifecycle<'_> {
    pub fn install(
        &self,
        config: &NodeConfig,
        source: &Source<'_>,
        downloads: &Path,
        provenance: &dyn Provenance,
    ) -> anyhow::Result<Version> {
        claim(self.root)?;
        let wanted = source.version()?;
        if let Some(current) = linked(&self.root.path(CURRENT))? {
            ensure!(
                current == wanted,
                "version {current} is installed: use update"
            );
        } else {
            self.place(wanted, source, downloads, provenance)?;
            self.switch(wanted)?;
        }
        write(self.root, self.system, config)?;
        Ok(wanted)
    }

    pub fn start(&self) -> anyhow::Result<bool> {
        self.current()?;
        if self.control.is_running()? {
            return Ok(false);
        }
        self.start_with_current_files()?;
        Ok(true)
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
        ensure!(wanted != current, "version {current} is already installed");
        ensure!(
            wanted > current || options.allow_downgrade,
            "version {wanted} is older than {current}"
        );
        self.refuse_running_agents(options.force)?;
        let state = State::load(self.root)?;
        self.place(wanted, source, downloads, provenance)?;
        self.as_before(|| {
            replace(
                &Replaced { node: self, state },
                current,
                wanted,
                options.drill,
            )
        })?;
        Ok(wanted)
    }

    pub fn rollback(&self, force: bool) -> anyhow::Result<Version> {
        let state = State::load(self.root)?;
        let previous = state
            .previous
            .context("there is no previous version to return to")?;
        ensure!(
            self.version_path(previous).is_dir(),
            "version {previous} is no longer on this {MACHINE}"
        );
        self.refuse_running_agents(force)?;
        let state = State {
            previous: None,
            ..state
        };
        self.as_before(|| self.return_to(previous, state))?;
        Ok(previous)
    }

    pub fn join(&self, token: &str) -> anyhow::Result<()> {
        let config = self.config()?;
        self.refuse_running_agents(false)?;
        self.control.take_token(token)?;
        self.control.stop()?;
        self.start_with_current_files()?;
        let token = self.root.path(JOIN_TOKEN);
        for _ in 0..JOIN_ATTEMPTS {
            if !token.try_exists()? {
                return State {
                    joined: true,
                    ..State::load(self.root)?
                }
                .save(self.root);
            }
            std::thread::sleep(self.join_pause);
        }
        bail!(
            "the relay did not accept this node: the token may be old, or the relay cannot be reached at {}",
            config.relay_address
        )
    }

    pub fn current(&self) -> anyhow::Result<Version> {
        linked(&self.root.path(CURRENT))?.context("nothing is installed")
    }

    pub fn refuse_running_agents(&self, force: bool) -> anyhow::Result<()> {
        if force {
            return Ok(());
        }
        match self.control.agents()? {
            0 => Ok(()),
            count => bail!("{count} agents of the hub are running: wait for them or use --force"),
        }
    }

    fn as_before(&self, change: impl FnOnce() -> anyhow::Result<()>) -> anyhow::Result<()> {
        let ran = self.control.is_running()?;
        let changed = change();
        if !ran {
            self.control.stop()?;
        }
        changed
    }

    fn config(&self) -> anyhow::Result<NodeConfig> {
        NodeConfig::load(&self.root.path(CONFIG))
    }

    pub(crate) fn start_with_current_files(&self) -> anyhow::Result<()> {
        let config = self.config()?;
        write(self.root, self.system, &config)?;
        self.control.start(&config)
    }

    fn place(
        &self,
        version: Version,
        source: &Source<'_>,
        downloads: &Path,
        provenance: &dyn Provenance,
    ) -> anyhow::Result<()> {
        self.remove(version)?;
        stage(self.root, source, downloads, provenance, &[])?;
        Ok(())
    }

    fn switch(&self, version: Version) -> anyhow::Result<()> {
        point_to(&self.root.path(CURRENT), version).context("cannot switch the current version")
    }

    fn return_to(&self, version: Version, state: State) -> anyhow::Result<()> {
        self.control.stop()?;
        self.switch(version)?;
        self.databases(version).restore()?;
        state.save(self.root)?;
        self.start_with_current_files()
    }

    fn databases(&self, version: Version) -> Databases {
        Databases::new(&self.root.path(T3_DATA), &self.root.path(BACKUPS), version)
    }

    fn version_path(&self, version: Version) -> PathBuf {
        self.root.path(&format!("{VERSIONS}/{version}"))
    }

    fn remove(&self, version: Version) -> anyhow::Result<()> {
        remove_if_present(&self.version_path(version))
            .with_context(|| format!("cannot remove version {version}"))
    }
}

struct Replaced<'a, 'b> {
    node: &'a Lifecycle<'b>,
    state: State,
}

impl Node for Replaced<'_, '_> {
    fn stop(&self) -> anyhow::Result<()> {
        self.node.control.stop()
    }

    fn start(&self) -> anyhow::Result<()> {
        self.node.start_with_current_files()
    }

    fn back_up(&self, current: Version) -> anyhow::Result<()> {
        self.node.databases(current).back_up()
    }

    fn move_to(&self, wanted: Version, current: Version) -> anyhow::Result<()> {
        State {
            previous: Some(current),
            ..self.state
        }
        .save(self.node.root)?;
        self.node.switch(wanted)?;
        self.node.start_with_current_files()
    }

    fn return_to(&self, current: Version) -> anyhow::Result<()> {
        self.node.return_to(current, self.state)
    }

    fn remove(&self, version: Version) -> anyhow::Result<()> {
        self.node.remove(version)
    }

    fn prune(&self, current: Version, previous: Version) -> anyhow::Result<()> {
        keep_only(&self.node.root.path(VERSIONS), &[current, previous])?;
        Databases::keep_only(&self.node.root.path(BACKUPS), previous)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::{Cell, RefCell};

    use node_testing::system::FakeSystem;
    use node_testing::workshop::{FakeProvenance, Workshop, signed};

    use super::*;
    use crate::config::tests::example;
    use crate::layout::{COMMAND, GUARD_STATE, PRODUCT};
    use crate::system::files::tests::short_directory;

    #[derive(Default)]
    pub struct FakeControl {
        pub running: Cell<bool>,
        pub agents: Cell<usize>,
        pub failures: Cell<usize>,
        pub calls: RefCell<Vec<&'static str>>,
    }

    impl Control for FakeControl {
        fn is_running(&self) -> anyhow::Result<bool> {
            Ok(self.running.get())
        }

        fn start(&self, _: &NodeConfig) -> anyhow::Result<()> {
            self.calls.borrow_mut().push("start");
            if let Some(left) = self.failures.get().checked_sub(1) {
                self.failures.set(left);
                bail!("unhealthy");
            }
            self.running.set(true);
            Ok(())
        }

        fn stop(&self) -> anyhow::Result<()> {
            self.calls.borrow_mut().push("stop");
            self.running.set(false);
            Ok(())
        }

        fn agents(&self) -> anyhow::Result<usize> {
            Ok(self.agents.get())
        }

        fn take_token(&self, _: &str) -> anyhow::Result<()> {
            self.calls.borrow_mut().push("token");
            Ok(())
        }
    }

    pub struct Fixture {
        _directory: tempfile::TempDir,
        pub root: Root,
        workshop: Workshop,
        system: FakeSystem,
        pub control: FakeControl,
    }

    impl Fixture {
        pub fn new() -> Self {
            let directory = short_directory();
            let mut workshop = Workshop::new(&PRODUCT);
            workshop.components.truncate(1);
            Self {
                root: Root::at(&directory.path().join("AgentHub")),
                _directory: directory,
                workshop,
                system: FakeSystem::default(),
                control: FakeControl::default(),
            }
        }

        pub fn run<'a, T>(&'a self, action: impl FnOnce(&Lifecycle<'a>) -> T) -> T {
            action(&Lifecycle {
                root: &self.root,
                system: &self.system,
                control: &self.control,
                join_pause: Duration::ZERO,
            })
        }

        fn with_bundle<T>(&self, version: &str, action: impl FnOnce(&Source<'_>, &Path) -> T) -> T {
            let bundle = self.workshop.pack(version).expect("pack");
            let attestation = signed(&bundle);
            action(
                &Source {
                    product: &PRODUCT,
                    bundle: &bundle,
                    attestation: &attestation,
                },
                &self.workshop.downloads(),
            )
        }

        fn install_signed(&self, version: &str, accepts: bool) -> anyhow::Result<Version> {
            self.with_bundle(version, |source, downloads| {
                self.run(|node| {
                    node.install(&example(), source, downloads, &FakeProvenance { accepts })
                })
            })
        }

        pub fn install(&self, version: &str) -> anyhow::Result<Version> {
            self.install_signed(version, true)
        }

        pub fn update(&self, version: &str) -> anyhow::Result<Version> {
            self.with_bundle(version, |source, downloads| {
                self.run(|node| {
                    node.update(
                        source,
                        downloads,
                        &FakeProvenance { accepts: true },
                        UpdateOptions::default(),
                    )
                })
            })
        }

        fn version(&self) -> String {
            self.run(Lifecycle::current).expect("version").to_string()
        }

        fn has(&self, version: &str) -> bool {
            self.root.path(&format!("{VERSIONS}/{version}")).is_dir()
        }
    }

    #[test]
    fn an_install_starts_nothing_and_can_be_run_again() {
        let mac = Fixture::new();
        mac.install("0.1.0").expect("install");
        assert_eq!(mac.version(), "0.1.0");
        assert!(mac.root.path(COMMAND).is_file());
        assert!(mac.control.calls.borrow().is_empty());
        mac.install("0.1.0").expect("again");
        assert!(mac.install("0.2.0").is_err());
    }

    #[test]
    fn an_interrupted_install_starts_again() {
        let mac = Fixture::new();
        std::fs::create_dir_all(mac.root.path(&format!("{VERSIONS}/0.1.0/half"))).expect("half");
        std::fs::create_dir_all(mac.root.path(PRODUCT.incoming)).expect("incoming");
        mac.install("0.1.0").expect("install");
        assert!(!mac.root.path(CURRENT).join("half").exists());
    }

    #[test]
    fn an_unsigned_bundle_is_not_unpacked() {
        let mac = Fixture::new();
        assert!(mac.install_signed("0.1.0", false).is_err());
        assert!(!mac.has("0.1.0") && !mac.root.path(CURRENT).exists());
    }

    #[test]
    fn a_second_start_changes_nothing() {
        let mac = Fixture::new();
        assert!(mac.run(Lifecycle::start).is_err());
        mac.install("0.1.0").expect("install");
        assert!(mac.run(Lifecycle::start).expect("start"));
        assert!(!mac.run(Lifecycle::start).expect("second"));
        assert_eq!(*mac.control.calls.borrow(), ["start"]);
    }

    #[test]
    fn a_failed_update_brings_back_the_old_version_and_its_databases() {
        let mac = Fixture::new();
        mac.install("0.1.0").expect("install");
        mac.run(Lifecycle::start).expect("start");
        let database = mac.root.path(T3_DATA).join("state.sqlite");
        std::fs::create_dir_all(mac.root.path(T3_DATA)).expect("create");
        std::fs::write(&database, "old").expect("write");
        mac.control.failures.set(1);
        let error = mac.update("0.2.0").expect_err("unhealthy");
        assert!(format!("{error:#}").contains("version 0.1.0 is back"));
        assert_eq!(mac.version(), "0.1.0");
        assert!(!mac.has("0.2.0") && mac.control.running.get());
        assert!(mac.root.path(BACKUPS).join("0.1.0/state.sqlite").is_file());
        assert_eq!(State::load(&mac.root).expect("state").previous, None);
    }

    #[test]
    fn an_update_keeps_one_old_version_and_leaves_a_stopped_node_stopped() {
        let mac = Fixture::new();
        mac.install("0.1.0").expect("install");
        for version in ["0.2.0", "0.3.0"] {
            mac.update(version).expect("update");
            assert!(!mac.control.running.get());
        }
        assert!(!mac.has("0.1.0") && mac.has("0.2.0") && mac.has("0.3.0"));
        assert!(mac.update("0.2.0").is_err());
        mac.run(|node| node.rollback(false)).expect("back");
        assert_eq!(mac.version(), "0.2.0");
        assert!(mac.run(|node| node.rollback(false)).is_err());
    }

    #[test]
    fn running_agents_are_not_ended_by_an_update() {
        let mac = Fixture::new();
        mac.install("0.1.0").expect("install");
        mac.control.agents.set(2);
        assert!(mac.update("0.2.0").is_err());
        assert!(mac.control.calls.borrow().is_empty() && !mac.has("0.2.0"));
    }

    #[test]
    fn a_node_is_joined_when_the_token_is_used_up() {
        let mac = Fixture::new();
        mac.install("0.1.0").expect("install");
        mac.run(|node| node.join("token")).expect("join");
        assert!(State::load(&mac.root).expect("state").joined);
        assert_eq!(*mac.control.calls.borrow(), ["token", "stop", "start"]);
        std::fs::create_dir_all(mac.root.path(GUARD_STATE)).expect("create");
        std::fs::write(mac.root.path(JOIN_TOKEN), "token").expect("unused");
        let error = mac
            .run(|node| node.join("token"))
            .expect_err("not accepted");
        assert!(error.to_string().contains("did not accept"), "{error}");
    }
}
