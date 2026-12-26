use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use node_release::bundle::stage::{Source, stage};
use node_release::provenance::Provenance;
use node_release::replacement::{Node, replace};
use node_release::root::Root;
use node_release::system::{remove_if_present, replace_file, replace_link};
use node_release::version::{Version, keep_only, linked};

use crate::accounts::{check_owner, existing};
use crate::config::{MacConfig, Owner};
use crate::health::Health;
use crate::host::{Host, Person};
use crate::layout::{
    AGENTS, CONFIG, CURRENT, CURRENT_ADMIN, DAEMONS, GUARD_PROGRAM, GUARD_STATE, JOIN_TOKEN,
    PREFIX, STATE_DIRECTORY, VERSIONS,
};
use crate::plan::{directories, files};
use crate::services::{Service, Services};
use crate::state::State;
use crate::trust::Trust;

const JOIN_ATTEMPTS: u32 = 60;
const PS: &str = "/bin/ps";

#[derive(Clone, Copy, Debug, Default)]
pub struct UpdateOptions {
    pub force: bool,
    pub allow_downgrade: bool,
    pub drill: bool,
}

pub struct Lifecycle<'a> {
    pub root: &'a Root,
    pub host: &'a dyn Host,
    pub trust: Trust<'a>,
    pub health: &'a dyn Health,
    pub join_pause: Duration,
}

impl Lifecycle<'_> {
    pub fn install(
        &self,
        config: &MacConfig,
        source: &Source<'_>,
        downloads: &Path,
        provenance: &dyn Provenance,
    ) -> anyhow::Result<(Version, String)> {
        for path in [DAEMONS, AGENTS, PREFIX] {
            self.trust.require_existing(path)?;
        }
        check_owner(self.host, &config.owner)?;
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
        self.write_config(config)?;
        Ok((wanted, self.apply()?))
    }

    pub fn apply(&self) -> anyhow::Result<String> {
        self.current()?;
        let created = self.activate()?;
        self.services(&self.config()?.owner).stop()?;
        if let Err(error) = self.start().and_then(|()| self.check()) {
            self.stop().with_context(|| {
                format!("a service failed ({error:#}) and the rest did not stop")
            })?;
            return Err(error.context(
                "the services are stopped and the files stay: run the command again or uninstall",
            ));
        }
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
        if wanted == current {
            ensure!(!options.drill, "a drill needs a bundle of another version");
            self.apply()?;
            return Ok(current);
        }
        ensure!(
            wanted > current || options.allow_downgrade,
            "version {wanted} is older than {current}"
        );
        self.refuse_running_agents(options.force)?;
        let state = State::load(self.root)?;
        self.place(wanted, source, downloads, provenance)?;
        replace(
            &Replaced { node: self, state },
            current,
            wanted,
            options.drill,
        )?;
        Ok(wanted)
    }

    pub fn rollback(&self, force: bool) -> anyhow::Result<Version> {
        let state = State::load(self.root)?;
        let previous = state
            .previous
            .context("there is no previous version to return to")?;
        ensure!(
            self.version_path(previous).is_dir(),
            "version {previous} is no longer on this Mac"
        );
        self.refuse_running_agents(force)?;
        self.return_to(
            previous,
            State {
                previous: None,
                ..state
            },
        )?;
        Ok(previous)
    }

    pub fn join(&self) -> anyhow::Result<()> {
        let config = self.config()?;
        let guard = existing(self.host)?.context("the account of the guard is missing")?;
        self.host
            .feed_as(
                guard.person(),
                GUARD_PROGRAM,
                &["join", "--state-dir", GUARD_STATE],
            )
            .context("the guard did not take the token")?;
        self.services(&config.owner).restart(Service::Guard)?;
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

    pub fn stop(&self) -> anyhow::Result<()> {
        self.services(&self.config()?.owner).stop()
    }

    pub fn config(&self) -> anyhow::Result<MacConfig> {
        MacConfig::load(&self.root.path(CONFIG))
    }

    pub fn current(&self) -> anyhow::Result<Version> {
        linked(&self.root.path(CURRENT))?.context("nothing is installed")
    }

    pub fn refuse_running_agents(&self, force: bool) -> anyhow::Result<()> {
        if force {
            return Ok(());
        }
        let config = self.config()?;
        let t3 = self
            .services(&config.owner)
            .describe(Service::T3)
            .and_then(|running| running.process);
        let Some(t3) = t3 else {
            return Ok(());
        };
        let table = self
            .host
            .run(PS, &["-axo", "pid=,ppid=,comm="])
            .context("cannot list the processes")?;
        match agents_below(&table, t3) {
            0 => Ok(()),
            count => bail!("{count} agents of the hub are running: wait for them or use --force"),
        }
    }

    fn services<'b>(&'b self, owner: &'b Owner) -> Services<'b> {
        Services {
            system: self.host,
            owner,
        }
    }

    fn place(
        &self,
        version: Version,
        source: &Source<'_>,
        downloads: &Path,
        provenance: &dyn Provenance,
    ) -> anyhow::Result<()> {
        self.create_state()?;
        self.remove(version)?;
        stage(self.root, source, downloads, provenance, &[])?;
        Ok(())
    }

    fn create_state(&self) -> anyhow::Result<()> {
        std::fs::create_dir_all(self.root.path(STATE_DIRECTORY))
            .context("cannot create the state folder")
    }

    fn write_config(&self, config: &MacConfig) -> anyhow::Result<()> {
        replace_file(
            &self.root.path(CONFIG),
            config.text()?.as_bytes(),
            0o644,
            |staged| self.host.own(staged, 0, 0),
        )
        .context("cannot write node.json")
    }

    fn start(&self) -> anyhow::Result<()> {
        self.services(&self.config()?.owner).start()
    }

    fn check(&self) -> anyhow::Result<()> {
        self.health.check(&self.config()?)
    }

    fn switch(&self, version: Version) -> anyhow::Result<()> {
        replace_link(&self.root.path(CURRENT), &format!("versions/{version}"))
            .context("cannot switch the current version")
    }

    fn activate(&self) -> anyhow::Result<String> {
        self.trust.require(CURRENT_ADMIN)?;
        self.host
            .run(CURRENT_ADMIN, &["activate"])
            .context("cannot apply the configuration")
    }

    fn return_to(&self, version: Version, state: State) -> anyhow::Result<()> {
        self.stop()?;
        self.switch(version)?;
        self.databases("restore", version)?;
        state.save(self.root)?;
        self.activate()?;
        self.start()?;
        self.check()
    }

    fn databases(&self, action: &str, version: Version) -> anyhow::Result<()> {
        let owner = self.config()?.owner;
        let person = Person {
            uid: owner.uid,
            gid: owner.gid,
            home: &owner.home,
        };
        self.host
            .run_as(
                person,
                CURRENT_ADMIN,
                &["database", action, "--version", &version.to_string()],
            )
            .with_context(|| format!("database {action} failed"))?;
        Ok(())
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
        self.node.stop()
    }

    fn start(&self) -> anyhow::Result<()> {
        self.node.start()
    }

    fn back_up(&self, current: Version) -> anyhow::Result<()> {
        self.node.databases("backup", current)
    }

    fn move_to(&self, wanted: Version, current: Version) -> anyhow::Result<()> {
        State {
            previous: Some(current),
            ..self.state
        }
        .save(self.node.root)?;
        self.node.switch(wanted)?;
        self.node.activate()?;
        self.node.start()?;
        self.node.check()
    }

    fn return_to(&self, current: Version) -> anyhow::Result<()> {
        self.node.return_to(current, self.state)
    }

    fn remove(&self, version: Version) -> anyhow::Result<()> {
        self.node.remove(version)
    }

    fn prune(&self, current: Version, previous: Version) -> anyhow::Result<()> {
        keep_only(&self.node.root.path(VERSIONS), &[current, previous])?;
        self.node.databases("prune", previous)
    }
}

pub fn altered(root: &Root, config: &MacConfig, host: &dyn Host) -> anyhow::Result<Vec<String>> {
    use std::os::unix::fs::MetadataExt;

    let guard = existing(host)?.context("the account of the guard is missing")?;
    let mut altered = Vec::new();
    for entry in directories(config, guard)
        .into_iter()
        .chain(files(config, guard)?)
    {
        let path = root.path(&entry.path);
        let same = path.symlink_metadata().is_ok_and(|metadata| {
            metadata.uid() == entry.holder.user
                && metadata.gid() == entry.holder.group
                && metadata.mode() & 0o7777 == entry.mode
                && metadata.is_dir() == entry.text.is_none()
                && !metadata.is_symlink()
        }) && entry.text.as_ref().is_none_or(|text| {
            std::fs::read(&path).is_ok_and(|content| content == text.as_bytes())
        });
        if !same {
            altered.push(entry.path);
        }
    }
    Ok(altered)
}

fn agents_below(table: &str, ancestor: u32) -> usize {
    let processes: Vec<(u32, u32, &str)> = table
        .lines()
        .filter_map(|line| {
            let (process, rest) = line.trim().split_once(char::is_whitespace)?;
            let (parent, program) = rest.trim_start().split_once(char::is_whitespace)?;
            Some((process.parse().ok()?, parent.parse().ok()?, program.trim()))
        })
        .collect();
    let mut family = vec![ancestor];
    let mut index = 0;
    while let Some(&parent) = family.get(index) {
        let children = processes
            .iter()
            .filter(|&&(process, of, _)| of == parent && !family.contains(&process))
            .map(|&(process, ..)| process)
            .collect::<Vec<_>>();
        family.extend(children);
        index += 1;
    }
    processes
        .iter()
        .filter(|(process, _, program)| {
            family.contains(process)
                && Path::new(program)
                    .file_name()
                    .is_some_and(|name| name == "claude" || name == "codex")
        })
        .count()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use node_testing::workshop::{FakeProvenance, Workshop, signed};

    use super::*;
    use crate::config::tests::example;
    use crate::host::tests::FakeHost;
    use crate::layout::PRODUCT;

    const OWNER: &str = "NFSHomeDirectory: /Users/owner\nPrimaryGroupID: 20\nUniqueID: 501\n";

    #[derive(Default)]
    struct FakeHealth(RefCell<usize>);

    impl Health for FakeHealth {
        fn check(&self, _: &MacConfig) -> anyhow::Result<()> {
            let mut failures = self.0.borrow_mut();
            if *failures > 0 {
                *failures -= 1;
                bail!("unhealthy");
            }
            Ok(())
        }
    }

    struct Fixture {
        _directory: tempfile::TempDir,
        root: Root,
        workshop: Workshop,
        host: FakeHost,
        health: FakeHealth,
    }

    impl Fixture {
        fn new() -> Self {
            Self::with(FakeHost::failing(&["launchctl print"]))
        }

        fn with(host: FakeHost) -> Self {
            host.answer("-read /Users/owner", OWNER);
            host.answer("-list /Users", "_agentnode 450\nowner 501\n");
            host.answer("-list /Groups", "_agentnode 450\n");
            let directory = tempfile::tempdir().expect("directory");
            let root = Root::at(directory.path());
            for folder in [DAEMONS, AGENTS] {
                std::fs::create_dir_all(root.path(folder)).expect("create");
            }
            let mut workshop = Workshop::new(&PRODUCT);
            workshop.components.truncate(1);
            Self {
                _directory: directory,
                root,
                workshop,
                host,
                health: FakeHealth::default(),
            }
        }

        fn run<T>(&self, action: impl FnOnce(&Lifecycle<'_>) -> T) -> T {
            action(&Lifecycle {
                root: &self.root,
                host: &self.host,
                trust: Trust {
                    root: &self.root,
                    system: &self.host,
                    administrator: rustix::process::geteuid().as_raw(),
                },
                health: &self.health,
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

        fn install(&self, version: &str) -> anyhow::Result<Version> {
            self.with_bundle(version, |source, downloads| {
                self.run(|node| {
                    let trust = FakeProvenance { accepts: true };
                    node.install(&example(), source, downloads, &trust)
                        .map(|(version, _)| version)
                })
            })
        }

        fn update(&self, version: &str, options: UpdateOptions) -> anyhow::Result<Version> {
            self.with_bundle(version, |source, downloads| {
                self.run(|node| {
                    node.update(
                        source,
                        downloads,
                        &FakeProvenance { accepts: true },
                        options,
                    )
                })
            })
        }

        fn join(&self) -> Result<(), String> {
            self.run(|node| node.join().map_err(|error| format!("{error:#}")))
        }

        fn version(&self) -> String {
            linked(&self.root.path(CURRENT))
                .expect("link")
                .expect("version")
                .to_string()
        }

        fn has(&self, version: &str) -> bool {
            self.root.path(&format!("{VERSIONS}/{version}")).is_dir()
        }
    }

    #[test]
    fn an_install_can_be_run_again() {
        let mac = Fixture::new();
        mac.install("0.1.0").expect("install");
        assert_eq!(mac.version(), "0.1.0");
        assert!(mac.root.path(CURRENT_ADMIN).is_file());
        assert!(!mac.root.path(CURRENT).join("bin/claude").exists());
        mac.host.system.calls.borrow_mut().clear();
        mac.install("0.1.0").expect("again");
        assert!(mac.host.system.called("mac-node activate"));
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
    fn a_service_that_is_refused_stops_the_install_cleanly() {
        let mac = Fixture::with(FakeHost::failing(&["launchctl print", "bootstrap gui/"]));
        let error = mac.install("0.1.0").expect_err("refused");
        let text = format!("{error:#}");
        assert!(text.contains("does not work around"), "{text}");
        assert!(
            text.contains("run the command again or uninstall"),
            "{text}"
        );
        mac.host.system.failing.borrow_mut().pop();
        mac.install("0.1.0").expect("again");
    }

    #[test]
    fn a_folder_others_can_change_stops_the_install() {
        use std::os::unix::fs::PermissionsExt;

        let mac = Fixture::new();
        let path = mac.root.path(DAEMONS);
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o777)).expect("open");
        assert!(mac.install("0.1.0").is_err());
        assert!(!mac.root.path(PREFIX).exists());
        assert!(!mac.host.system.called("activate"));
    }

    #[test]
    fn an_unsigned_bundle_changes_nothing() {
        let mac = Fixture::new();
        mac.with_bundle("0.1.0", |source, downloads| {
            mac.run(|node| {
                let trust = FakeProvenance { accepts: false };
                node.install(&example(), source, downloads, &trust)
                    .expect_err("unsigned");
            });
        });
        assert!(!mac.has("0.1.0"));
        assert!(!mac.host.system.called("activate"));
    }

    #[test]
    fn a_failed_update_brings_back_the_old_version() {
        let mac = Fixture::new();
        mac.install("0.1.0").expect("install");
        *mac.health.0.borrow_mut() = 1;
        mac.host.system.calls.borrow_mut().clear();
        let error = mac
            .update("0.2.0", UpdateOptions::default())
            .expect_err("unhealthy");
        assert!(format!("{error:#}").contains("version 0.1.0 is back"));
        assert_eq!(mac.version(), "0.1.0");
        assert!(!mac.has("0.2.0"));
        let backup = mac
            .host
            .system
            .position("as 501 /Library/AgentNode/current/bin/mac-node database backup");
        assert!(backup < mac.host.system.position("activate"));
        assert!(backup < mac.host.system.position("database restore --version 0.1.0"));
        assert_eq!(State::load(&mac.root).expect("state").previous, None);
    }

    #[test]
    fn an_update_keeps_one_old_version_for_a_rollback() {
        let mac = Fixture::new();
        mac.install("0.1.0").expect("install");
        for version in ["0.2.0", "0.3.0"] {
            mac.update(version, UpdateOptions::default())
                .expect("update");
        }
        assert!(!mac.has("0.1.0") && mac.has("0.2.0") && mac.has("0.3.0"));
        assert!(mac.update("0.2.0", UpdateOptions::default()).is_err());
        assert_eq!(
            mac.run(|node| node.rollback(false))
                .expect("back")
                .to_string(),
            "0.2.0"
        );
        assert_eq!(mac.version(), "0.2.0");
        assert!(mac.run(|node| node.rollback(false)).is_err());
    }

    #[test]
    fn the_token_is_never_an_argument_and_is_used_once() {
        let mac = Fixture::new();
        mac.install("0.1.0").expect("install");
        mac.join().expect("join");
        assert!(State::load(&mac.root).expect("state").joined);
        let calls = mac.host.calls();
        let join: Vec<_> = calls
            .iter()
            .filter(|call| call.contains(" join "))
            .collect();
        assert_eq!(
            join,
            [
                "feed 450 /Library/AgentNode/current/bin/hub-guard join --state-dir /Library/AgentNode/guard-state"
            ]
        );
        std::fs::create_dir_all(mac.root.path(GUARD_STATE)).expect("create");
        std::fs::write(mac.root.path(JOIN_TOKEN), "token").expect("unused");
        let error = mac.join().expect_err("not accepted");
        assert!(error.contains("did not accept"), "{error}");
    }

    #[test]
    fn only_agents_below_the_t3_of_the_hub_count() {
        let table = "    1     0 /sbin/launchd\n   70     1 /Library/AgentNode/current/t3/t3\n   71    70 /bin/zsh\n   72    71 /Users/a b/bin/claude\n   73    70 codex\n   90     1 /opt/homebrew/bin/claude\n";
        assert_eq!(agents_below(table, 70), 2);
        assert_eq!(agents_below(table, 71), 1);
    }
}
