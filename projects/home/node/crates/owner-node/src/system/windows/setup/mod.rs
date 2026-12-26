mod dialogue;
mod download;
mod invitation;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, ensure};
use node_release::bundle::stage::{Source, listed, verify};
use node_release::finding::failed;
use node_release::provenance::Provenance;
use node_release::root::Root;
use node_release::system::remove_if_present;
use node_release::version::{Version, linked};

pub use self::dialogue::{Dialogue, Window};
pub use self::download::{Curl, Downloads};
use self::invitation::Invitation;
use super::environment::unseen;
use crate::check::Check;
use crate::config::{NodeConfig, T3_PORT};
use crate::control::{Background, guard_answers};
use crate::draft::Draft;
use crate::files::claim;
use crate::launch::text;
use crate::layout::{COMMAND, CONFIG, CURRENT, PRODUCT};
use crate::lifecycle::{Lifecycle, UpdateOptions};
use crate::plan::{describe, has_t3_policy};
use crate::process::Local;
use crate::record::lock_claimed;
use crate::state::State;

const JOIN_PAUSE: Duration = Duration::from_millis(500);
const CHECKS: u32 = 10;
const CHECK_PAUSE: Duration = Duration::from_secs(3);

pub struct Setup<'a> {
    pub root: &'a Root,
    pub version: Version,
    pub sha256: &'a str,
    pub node: &'a str,
    pub home: PathBuf,
    pub caller_path: Option<String>,
    pub work: &'a Path,
    pub downloads: &'a dyn Downloads,
    pub dialogue: &'a dyn Dialogue,
    pub provenance: &'a dyn Provenance,
}

struct Files {
    folder: tempfile::TempDir,
    bundle: PathBuf,
    attestation: PathBuf,
}

impl Files {
    fn source(&self) -> Source<'_> {
        Source {
            product: &PRODUCT,
            bundle: &self.bundle,
            attestation: &self.attestation,
        }
    }

    fn components(&self) -> PathBuf {
        self.folder.path().join("components")
    }
}

fn step(text: &str) {
    println!("== {text} ==");
}

impl Setup<'_> {
    pub fn run(&self) -> anyhow::Result<()> {
        let installed = linked(&self.root.path(CURRENT))?;
        if let Some(installed) = installed {
            ensure!(
                self.version >= installed,
                "{installed} is installed and {} is older: use rollback",
                self.version
            );
        }
        let config_file = self.root.path(CONFIG);
        let config = config_file
            .try_exists()?
            .then(|| NodeConfig::load(&config_file))
            .transpose()?;
        let ready = config.is_some() && installed == Some(self.version);
        let files = if ready { None } else { Some(self.fetch()?) };
        let joined = config.is_some() && State::load(self.root)?.joined;
        let invitation = if joined {
            None
        } else {
            Some(Invitation::parse(&self.dialogue.invitation()?)?)
        };
        let (config, token) = self.settled(config, invitation)?;
        print!("{}", describe(self.root, &config, has_t3_policy())?);
        println!("Version   {}", self.version);
        ensure!(
            self.dialogue.agrees("Do this?")?,
            "stopped, nothing was changed"
        );
        self.bring_up(&config, installed, files.as_ref(), token.as_deref())?;
        self.accept(&config)
    }

    fn settled(
        &self,
        config: Option<NodeConfig>,
        invitation: Option<Invitation>,
    ) -> anyhow::Result<(NodeConfig, Option<String>)> {
        match (config, invitation) {
            (Some(config), None) => Ok((config, None)),
            (Some(config), Some(invitation)) => {
                invitation.is_for(&config)?;
                Ok((config, Some(invitation.token)))
            }
            (None, invitation) => {
                let invitation = invitation.context("an invitation is needed")?;
                self.name_unseen()?;
                let config = Draft {
                    node: self.node.to_owned(),
                    relay: invitation.relay,
                    home: self.home.clone(),
                    caller_path: self.caller_path.clone(),
                    agents: BTreeMap::new(),
                    t3_port: T3_PORT,
                }
                .config()?;
                Ok((config, Some(invitation.token)))
            }
        }
    }

    fn name_unseen(&self) -> anyhow::Result<()> {
        let names = unseen(|name| std::env::var_os(name).is_some());
        if names.is_empty() {
            return Ok(());
        }
        println!(
            "The agents of the hub will not get these variables, so a login or a proxy that needs them will not work: {}",
            names.join(", ")
        );
        ensure!(
            self.dialogue.agrees("Go on without them?")?,
            "stopped, nothing was changed"
        );
        Ok(())
    }

    fn fetch(&self) -> anyhow::Result<Files> {
        let folder = tempfile::tempdir_in(self.work).context("cannot make a temporary folder")?;
        let files = Files {
            bundle: folder.path().join(PRODUCT.file_name(self.version)),
            attestation: folder.path().join("attestation.json"),
            folder,
        };
        step(&format!("download version {}", self.version));
        self.downloads.bundle(self.sha256, &files.bundle)?;
        self.downloads
            .attestation(self.sha256, &files.attestation)?;
        verify(&files.source(), self.provenance)?;
        std::fs::create_dir(files.components())?;
        for component in listed(&files.bundle)? {
            step(&format!(
                "download {} {}",
                component.name, component.version
            ));
            let to = files.components().join(&component.name);
            self.downloads.component(&component.url, &to)?;
        }
        Ok(files)
    }

    fn bring_up(
        &self,
        config: &NodeConfig,
        installed: Option<Version>,
        files: Option<&Files>,
        token: Option<&str>,
    ) -> anyhow::Result<()> {
        claim(self.root)?;
        let _lock = lock_claimed(self.root)?;
        let node = Lifecycle {
            root: self.root,
            system: &Local,
            control: &Background(self.root),
            join_pause: JOIN_PAUSE,
        };
        if let Some(files) = files {
            self.place(&node, config, installed, files)?;
        }
        let Some(token) = token else {
            step("start");
            return node.start().map(drop);
        };
        step("join the relay and start");
        node.join(token)
    }

    fn place(
        &self,
        node: &Lifecycle<'_>,
        config: &NodeConfig,
        installed: Option<Version>,
        files: &Files,
    ) -> anyhow::Result<()> {
        let source = files.source();
        let components: &Path = &files.components();
        let configured = self.root.path(CONFIG).try_exists()?;
        if configured && let Some(installed) = installed {
            step(&format!("update {installed} to {}", self.version));
            let options = UpdateOptions::default();
            return node
                .update(&source, components, self.provenance, options)
                .map(drop);
        }
        step(&format!("install {}", self.version));
        if installed.is_some_and(|installed| installed != self.version) {
            node.control.stop()?;
            remove_if_present(&self.root.path(CURRENT))?;
        }
        node.install(config, &source, components, self.provenance)
            .map(drop)
    }

    fn accept(&self, config: &NodeConfig) -> anyhow::Result<()> {
        step("self-check");
        let check = || {
            Check {
                root: self.root,
                system: &Local,
                config,
                now: SystemTime::now(),
            }
            .run()
        };
        let mut findings = check();
        for _ in 1..CHECKS {
            if !failed(&findings) {
                break;
            }
            std::thread::sleep(CHECK_PAUSE);
            findings = check();
        }
        for finding in &findings {
            println!("{finding}");
        }
        ensure!(
            !failed(&findings),
            "a check failed: fix it and run this again. To stop the node: {} stop",
            text(self.root, COMMAND)
        );
        Ok(())
    }
}

pub fn has_clients(root: &Root) -> anyhow::Result<bool> {
    Ok(guard_answers(root)?.lines().any(|line| {
        let mut words = line.split_whitespace();
        words.next() == Some("clients") && words.next() != Some("0")
    }))
}
