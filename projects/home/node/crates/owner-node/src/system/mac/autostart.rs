use std::fmt::Write as _;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail, ensure};
use node_release::bundle::archive::Hashing;
use node_release::finding::Finding;
use node_release::root::Root;
use node_release::system::{CommandError, System, remove_if_present, replace_file};

use super::files::is_closed;
use super::layout::{LABEL, LAUNCHER, LAUNCHER_PROGRAM};
use crate::config::NodeConfig;
use crate::control::{Background, Control};
use crate::launch::{open_log, text};
use crate::layout::{CONFIG, LOGS, installed};
use crate::lifecycle::Lifecycle;
use crate::process::own_account;

pub const LAUNCHCTL: &str = "/bin/launchctl";

const TEMPLATE: &str = include_str!("../../../templates/launch-agent.plist");
const RELEASED_LAUNCHERS: &str = include_str!("../../../templates/launchers.sha256");
const FOLDER: &str = "Library/LaunchAgents";
const UNLOADED_WITHIN: Duration = Duration::from_secs(75);
const LOADED_WITHIN: Duration = Duration::from_secs(5);
const PAUSE: Duration = Duration::from_millis(250);
const WINDOW_AHEAD: &str = "macOS may ask in a window whether Agent Hub may access a folder, at this or a later start. Answer it on the screen of this Mac: T3 does not work until then.";
const WINDOW_NOW: &str =
    "The node restarts now. Without an answer within a minute autostart goes off again.";
const WINDOW_LIKELY: &str = "autostart is on, so macOS is probably asking in a window whether Agent Hub may access a folder: answer it on the screen of this Mac";

#[derive(Clone, Copy, Debug, Default)]
pub struct AutostartOptions {
    pub force: bool,
    pub replace_launcher: bool,
}

fn file(home: &Path) -> PathBuf {
    home.join(FOLDER).join(format!("{LABEL}.plist"))
}

fn element(text: &str) -> String {
    let mut element = "<string>".to_owned();
    for character in text.chars() {
        match character {
            '&' => element.push_str("&amp;"),
            '<' => element.push_str("&lt;"),
            '>' => element.push_str("&gt;"),
            other => element.push(other),
        }
    }
    element + "</string>"
}

fn planned(root: &Root) -> String {
    TEMPLATE
        .replace("<string>{label}</string>", &element(LABEL))
        .replace(
            "<string>{launcher}</string>",
            &element(&text(root, LAUNCHER)),
        )
        .replace(
            "<string>{log}</string>",
            &element(&text(root, &format!("{LOGS}/supervisor.log"))),
        )
}

fn found(home: &Path) -> anyhow::Result<Option<String>> {
    match std::fs::read_to_string(file(home)) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("cannot read the autostart file"),
    }
}

pub fn is_on(root: &Root, home: &Path) -> anyhow::Result<bool> {
    let own = element(&text(root, LAUNCHER));
    Ok(found(home)?.is_some_and(|text| text.contains(&own)))
}

pub fn explain(root: &Root, home: &Path, error: anyhow::Error) -> anyhow::Error {
    let is_silent = error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|cause| matches!(cause.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut));
    if is_silent && is_on(root, home).unwrap_or_default() {
        return anyhow!("{error:#}; {WINDOW_LIKELY}");
    }
    error
}

fn is_released(launcher: &[u8]) -> anyhow::Result<bool> {
    let digest = Hashing::new(launcher).finish()?;
    Ok(RELEASED_LAUNCHERS.lines().any(|line| line == digest))
}

pub struct Launchd<'a> {
    pub root: &'a Root,
    pub home: PathBuf,
    pub system: &'a dyn System,
    pub launchctl: String,
}

impl<'a> Launchd<'a> {
    #[must_use]
    pub fn new(root: &'a Root, system: &'a dyn System, launchctl: String) -> Self {
        let home = NodeConfig::load(&root.path(CONFIG)).map_or_else(
            |_| std::env::home_dir().unwrap_or_default(),
            |config| config.owner.home,
        );
        Self {
            root,
            home,
            system,
            launchctl,
        }
    }

    pub fn is_on(&self) -> anyhow::Result<bool> {
        is_on(self.root, &self.home)
    }

    fn run(&self, arguments: &[&str]) -> Result<String, CommandError> {
        self.system.run(&self.launchctl, arguments)
    }

    fn is_loaded(&self) -> anyhow::Result<bool> {
        match self.run(&["print", &format!("{}/{LABEL}", domain()?)]) {
            Ok(_) => Ok(true),
            Err(CommandError::Failed { .. }) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    fn unload(&self) -> anyhow::Result<()> {
        if !self.is_loaded()? {
            return Ok(());
        }
        let asked = self.run(&["bootout", &format!("{}/{LABEL}", domain()?)]);
        let started = Instant::now();
        while self.is_loaded()? {
            if started.elapsed() > UNLOADED_WITHIN {
                asked?;
                bail!("launchd does not let go of the node");
            }
            std::thread::sleep(PAUSE);
        }
        Ok(())
    }

    fn load(&self) -> anyhow::Result<()> {
        let file = file(&self.home).display().to_string();
        let started = Instant::now();
        while let Err(error) = self.run(&["bootstrap", &domain()?, &file]) {
            if started.elapsed() > LOADED_WITHIN {
                return Err(error).context(
                    "launchd did not take the node: you must be logged in on the screen, and Agent Hub must be allowed in System Settings > General > Login Items & Extensions",
                );
            }
            std::thread::sleep(PAUSE);
        }
        Ok(())
    }

    fn place(&self, replace_launcher: bool) -> anyhow::Result<()> {
        let launcher = self.root.path(LAUNCHER);
        if replace_launcher || !launcher.try_exists()? {
            let shipped = std::fs::read(installed(self.root, LAUNCHER_PROGRAM)?)
                .context("this version has no launcher")?;
            ensure!(
                is_released(&shipped)?,
                "the launcher of this version is damaged"
            );
            replace_file(&launcher, &shipped, 0o700, |_| Ok(()))
                .context("cannot place the launcher")?;
        }
        std::fs::create_dir_all(self.home.join(FOLDER))
            .context("cannot create the folder of the autostart file")?;
        let planned = planned(self.root);
        replace_file(&file(&self.home), planned.as_bytes(), 0o600, |_| Ok(()))
            .context("cannot write the autostart file")
    }

    fn take_away(&self) -> anyhow::Result<()> {
        if self.is_on()? {
            remove_if_present(&file(&self.home)).context("cannot remove the autostart file")?;
        }
        Ok(())
    }

    fn known_launcher(&self) -> anyhow::Result<()> {
        let launcher = self.root.path(LAUNCHER);
        let content = std::fs::read(&launcher).context("cannot read the launcher")?;
        ensure!(
            is_released(&content)? && is_closed(&launcher),
            "{} was changed or is no longer supported: `autostart on --replace-launcher` replaces it, and macOS then asks again for access to the folders",
            launcher.display()
        );
        Ok(())
    }

    pub fn findings(&self) -> anyhow::Result<Vec<Finding>> {
        if !self.is_on()? {
            return Ok(Vec::new());
        }
        let planned =
            found(&self.home)? == Some(planned(self.root)) && is_closed(&file(&self.home));
        let launcher = self.known_launcher();
        let loaded = self.is_loaded()?;
        Ok(vec![
            Finding::new(
                planned,
                "the autostart file is as planned",
                if planned {
                    file(&self.home).display().to_string()
                } else {
                    "it is not: use stop, then start".to_owned()
                },
            ),
            Finding::new(
                launcher.is_ok(),
                "the launcher is a released one",
                launcher.map_or_else(|error| format!("{error:#}"), |()| text(self.root, LAUNCHER)),
            ),
            Finding::new(
                loaded,
                "launchd keeps the node",
                if loaded {
                    LABEL
                } else {
                    "it does not: use stop, then start"
                },
            ),
        ])
    }
}

fn domain() -> anyhow::Result<String> {
    Ok(format!("gui/{}", own_account()?))
}

pub struct Kept<'a> {
    pub background: Background<'a>,
    pub launchd: Launchd<'a>,
}

impl Control for Kept<'_> {
    fn is_running(&self) -> anyhow::Result<bool> {
        self.background.is_running()
    }

    fn start(&self, config: &NodeConfig) -> anyhow::Result<()> {
        if !self.launchd.is_on()? {
            return self.background.start(config);
        }
        self.stop()?;
        self.launchd.place(false)?;
        open_log(self.launchd.root, "supervisor")?;
        let started = self
            .launchd
            .load()
            .and_then(|()| self.background.healthy(config, None));
        Background::or_stop(started, || self.stop())
    }

    fn stop(&self) -> anyhow::Result<()> {
        if self.launchd.is_on()? {
            self.launchd.unload()?;
        }
        self.background.stop()
    }

    fn agents(&self) -> anyhow::Result<usize> {
        self.background.agents()
    }

    fn take_token(&self, token: &str) -> anyhow::Result<()> {
        self.background.take_token(token)
    }

    fn leave_the_system(&self) -> anyhow::Result<()> {
        self.launchd.take_away()
    }
}

pub fn on(
    node: &Lifecycle<'_>,
    kept: &Kept<'_>,
    options: AutostartOptions,
) -> anyhow::Result<String> {
    let launchd = &kept.launchd;
    node.current()?;
    let running = kept.is_running()?;
    let was_on = launchd.is_on()?;
    if was_on && !options.replace_launcher && (!running || launchd.is_loaded()?) {
        return Ok("autostart is on already".to_owned());
    }
    ensure!(
        was_on || found(&launchd.home)?.is_none(),
        "{} belongs to another folder: switch autostart off there first",
        file(&launchd.home).display()
    );
    if !options.replace_launcher && launchd.root.path(LAUNCHER).try_exists()? {
        launchd.known_launcher()?;
    }
    node.refuse_running_agents(options.force)?;
    println!("{WINDOW_AHEAD}");
    if running {
        println!("{WINDOW_NOW}");
    }
    launchd
        .run(&["enable", &format!("{}/{LABEL}", domain()?)])
        .context("launchd does not answer")?;
    launchd.place(options.replace_launcher)?;
    let mut message = "autostart is on: the node starts when you log in to this Mac".to_owned();
    if !running {
        message.push_str("; it is stopped now, `start` starts it");
        return Ok(message);
    }
    if let Err(error) = node.start_with_current_files() {
        launchd.take_away()?;
        node.start_with_current_files().with_context(|| {
            format!("autostart failed ({error:#}), and the node did not start without it")
        })?;
        return Err(error.context("autostart is off again, and the node runs without it"));
    }
    write!(message, "; it was restarted and launchd keeps it now")?;
    Ok(message)
}

pub fn off(kept: &Kept<'_>) -> anyhow::Result<String> {
    let launchd = &kept.launchd;
    if !launchd.is_on()? {
        return Ok("autostart is off already".to_owned());
    }
    let running = kept.is_running()?;
    if !running {
        launchd.unload()?;
    }
    launchd.take_away()?;
    Ok(if running {
        "autostart is off; the node and its agents run on until `stop` or until you log out"
    } else {
        "autostart is off; the node is stopped"
    }
    .to_owned())
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, TcpListener};

    use super::*;
    use crate::control::answers;

    #[test]
    fn the_file_names_the_launcher_and_nothing_stays_open() {
        let root = Root::at(Path::new("/Users/a & b/AgentHub"));
        let planned = planned(&root);
        assert!(planned.contains("<string>/Users/a &amp; b/AgentHub/Agent Hub</string>"));
        assert!(planned.contains("/AgentHub/logs/supervisor.log</string>"));
        assert!(!planned.contains('{'), "{planned}");
    }

    #[test]
    fn a_file_of_another_folder_is_not_ours() {
        let home = tempfile::tempdir().expect("home");
        let own = Root::at(&home.path().join("AgentHub"));
        assert!(!is_on(&own, home.path()).expect("no file"));
        std::fs::create_dir_all(home.path().join(FOLDER)).expect("create");
        let other = Root::at(&home.path().join("Other"));
        std::fs::write(file(home.path()), planned(&other)).expect("write");
        assert!(!is_on(&own, home.path()).expect("foreign"));
        std::fs::write(file(home.path()), planned(&own)).expect("write");
        assert!(is_on(&own, home.path()).expect("own"));
    }

    #[test]
    fn a_silent_t3_points_to_the_window_only_with_autostart() {
        let home = tempfile::tempdir().expect("home");
        let root = Root::at(&home.path().join("AgentHub"));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        let explained = || {
            let error = answers(port).expect_err("no answer");
            format!("{:#}", explain(&root, home.path(), error))
        };
        assert!(!explained().contains(WINDOW_LIKELY));
        std::fs::create_dir_all(home.path().join(FOLDER)).expect("create");
        std::fs::write(file(home.path()), planned(&root)).expect("write");
        let silent = explained();
        assert!(
            silent.starts_with("T3 does not answer: ") && silent.ends_with(WINDOW_LIKELY),
            "{silent}"
        );
        drop(listener);
        assert!(!explained().contains(WINDOW_LIKELY));
    }

    #[test]
    fn the_built_launcher_is_a_listed_one() {
        let path = std::env::var_os("NODE_LAUNCHER_BIN").expect("NODE_LAUNCHER_BIN");
        let launcher = std::fs::read(path).expect("read");
        assert!(
            is_released(&launcher).expect("digest"),
            "the launcher has new bytes, {}: read \"The launcher\" in MAC.md before you add them to launchers.sha256",
            Hashing::new(launcher.as_slice()).finish().expect("digest")
        );
        assert!(!is_released(b"other").expect("digest"));
    }
}
