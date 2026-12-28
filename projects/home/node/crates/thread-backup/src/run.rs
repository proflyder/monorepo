use std::fmt::Write as _;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use node_release::system::{complete, create_private_directory, remove_if_present};

use crate::archive::{Manifest, build, digest};
use crate::catalog::{Catalog, read};
use crate::config::{Config, Server};
use crate::keys::{PrivateKey, PublicKey};
use crate::restore::check;
use crate::send::{Answer, NO_ACCOUNT, Sender};
use crate::sessions::{Homes, Sessions};
use crate::snapshot::Selection;
use crate::state::{Built, Failure, Foreign, Sent, State, day};

const PATIENCE: Duration = Duration::from_secs(5);
const LOCK_PAUSE: Duration = Duration::from_millis(50);
const SSH: &str = "/usr/bin/ssh";
const SSH_KEYGEN: &str = "/usr/bin/ssh-keygen";

#[derive(Clone, Debug)]
pub struct Backup {
    folder: PathBuf,
    database: PathBuf,
    homes: Homes,
    pub ssh: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent(Built),
    AlreadySent(String),
}

impl Backup {
    #[must_use]
    pub fn new(folder: &Path, database: &Path, homes: Homes) -> Self {
        Self {
            folder: folder.to_owned(),
            database: database.to_owned(),
            homes,
            ssh: SSH.into(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    fn config_path(&self) -> PathBuf {
        self.path("config.json")
    }

    fn state_path(&self) -> PathBuf {
        self.path("state.json")
    }

    fn copy_path(&self) -> PathBuf {
        self.path("last.tar.zst.age")
    }

    fn probe_path(&self) -> PathBuf {
        self.path("probe.tar.zst.age")
    }

    fn key_path(&self) -> PathBuf {
        self.path("sender_ed25519")
    }

    pub fn config(&self) -> anyhow::Result<Option<Config>> {
        Config::load(&self.config_path())
    }

    fn required_config(&self) -> anyhow::Result<Config> {
        self.config()?
            .context("the copies are not set up: use `backup keygen`, then `backup init`")
    }

    pub fn state(&self) -> anyhow::Result<State> {
        State::load(&self.state_path())
    }

    fn lock(&self) -> anyhow::Result<File> {
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.path("lock"))?;
        let asked = Instant::now();
        while let Err(error) = lock.try_lock() {
            ensure!(
                matches!(error, TryLockError::WouldBlock) && asked.elapsed() < PATIENCE,
                "another copy is being made"
            );
            sleep(LOCK_PAUSE);
        }
        Ok(lock)
    }

    pub fn init(&self, key: &PublicKey) -> anyhow::Result<String> {
        let _lock = self.lock()?;
        let old = self.config()?;
        let config = Config {
            public_key: key.to_string(),
            server: old.as_ref().and_then(|old| old.server.clone()),
            projects: old.map(|old| old.projects).unwrap_or_default(),
        };
        let work = self.fresh_work()?;
        remove_if_present(&self.copy_path())?;
        remove_if_present(&self.probe_path())?;
        let nothing = Selection {
            catalog: Catalog::default(),
            files: Vec::new(),
            missing: Vec::new(),
        };
        build(nothing, key, &work, &self.probe_path(), 0)?;
        config.save(&self.config_path())?;
        self.sender_key()
    }

    fn sender_key(&self) -> anyhow::Result<String> {
        let key = self.key_path();
        let public = key.with_extension("pub");
        if !key.try_exists()? || !public.try_exists()? {
            remove_if_present(&key)?;
            remove_if_present(&public)?;
            let made = complete(
                Command::new(SSH_KEYGEN)
                    .args(["-q", "-t", "ed25519", "-N", "", "-C", "t3-backup", "-f"])
                    .arg(&key)
                    .stdin(Stdio::null()),
            );
            if let Err(error) = made {
                ensure!(
                    !error.to_string().contains(NO_ACCOUNT),
                    "ssh-keygen cannot look up your account, because this terminal is older than your login session: quit the terminal app, open it again and repeat the command; the public key is kept"
                );
                return Err(error).context("cannot create the key of the sender");
            }
        }
        Ok(std::fs::read_to_string(public)?.trim().to_owned())
    }

    pub fn set_server(&self, server: Server) -> anyhow::Result<()> {
        let _lock = self.lock()?;
        let mut config = self.required_config()?;
        config.server = Some(server);
        config.save(&self.config_path())
    }

    pub fn add_project(&self, folder: &Path) -> anyhow::Result<PathBuf> {
        let _lock = self.lock()?;
        let mut config = self.required_config()?;
        let folder = folder
            .canonicalize()
            .with_context(|| format!("cannot open {}", folder.display()))?;
        let found = read(&self.database, std::slice::from_ref(&folder))?;
        ensure!(
            !found.projects.is_empty(),
            "{} is not a project of T3",
            folder.display()
        );
        if !config.projects.contains(&folder) {
            config.projects.push(folder.clone());
            config.save(&self.config_path())?;
        }
        Ok(folder)
    }

    pub fn remove_project(&self, folder: &Path) -> anyhow::Result<()> {
        let _lock = self.lock()?;
        let mut config = self.required_config()?;
        let real = folder.canonicalize().unwrap_or_else(|_| folder.to_owned());
        let before = config.projects.len();
        config
            .projects
            .retain(|path| *path != real && path != folder);
        ensure!(
            config.projects.len() < before,
            "{} is not on the list",
            folder.display()
        );
        config.save(&self.config_path())
    }

    pub fn ready(&self) -> anyhow::Result<()> {
        let config = self.required_config()?;
        ensure!(
            config.server.is_some(),
            "there is no server: use `backup server`"
        );
        ensure!(
            !config.projects.is_empty(),
            "no project is chosen: use `backup project add`"
        );
        Ok(())
    }

    pub fn begin(&self, now: i64) -> anyhow::Result<()> {
        let _lock = self.lock()?;
        let mut state = self.state()?;
        state.since = Some(now);
        state.save(&self.state_path())
    }

    fn select(&self, config: &Config) -> anyhow::Result<Selection> {
        let catalog = read(&self.database, &config.projects)?;
        Selection::new(catalog, &Sessions::index(&self.homes)?)
    }

    pub fn plan(&self) -> anyhow::Result<String> {
        let selection = self.select(&self.required_config()?)?;
        let size = |name: &str| {
            let file = selection.files.iter().find(|file| file.name == name);
            file.and_then(|file| file.path.metadata().ok())
                .map_or(0, |file| file.len())
        };
        let mut text = String::new();
        for project in &selection.catalog.projects {
            writeln!(text, "{}", project.folder.display())?;
            for thread in &project.threads {
                let files = thread.sessions.iter().flat_map(|session| &session.files);
                let bytes = files.map(|name| size(name)).sum();
                let archived = if thread.archived { " (archived)" } else { "" };
                writeln!(
                    text,
                    "  {:>9}  {}{archived}",
                    megabytes(bytes),
                    thread.title
                )?;
            }
        }
        let total = selection.files.iter().map(|file| size(&file.name)).sum();
        writeln!(
            text,
            "copied: {} threads, {} files, {} before compression",
            selection.threads(),
            selection.files.len(),
            megabytes(total)
        )?;
        for folder in &selection.catalog.gone {
            writeln!(text, "not found in T3: {}", folder.display())?;
        }
        for folder in &selection.catalog.others {
            writeln!(text, "not chosen: {}", folder.display())?;
        }
        for note in selection.missing.iter().chain(&selection.catalog.skipped) {
            writeln!(text, "not copied: {note}")?;
        }
        Ok(text)
    }

    pub fn now(&self, now: i64) -> anyhow::Result<Outcome> {
        let _lock = self.lock()?;
        let mut state = self.state()?;
        let outcome = self.make(&mut state, now);
        state.failure = outcome.as_ref().err().map(|error| Failure {
            at: now,
            reason: format!("{error:#}"),
        });
        state.save(&self.state_path())?;
        outcome
    }

    fn make(&self, state: &mut State, now: i64) -> anyhow::Result<Outcome> {
        let config = self.required_config()?;
        let server = config
            .server
            .as_ref()
            .context("there is no server: use `backup server`")?;
        let today = day(now);
        if state.sent.as_ref().is_some_and(|sent| sent.day == today) {
            return Ok(Outcome::AlreadySent(today));
        }
        let built = self.built(state, &config, now)?;
        let sender = Sender {
            ssh: &self.ssh,
            server,
            key: &self.key_path(),
            known_hosts: &self.path("known_hosts"),
        };
        match sender.send(&self.copy_path(), &built)? {
            Answer::Stored(day) => {
                state.sent = Some(Sent {
                    day,
                    at: now,
                    copy: built.clone(),
                });
                Ok(Outcome::Sent(built))
            }
            Answer::Taken(day) if state.sent.as_ref().is_some_and(|sent| sent.day == day) => {
                Ok(Outcome::AlreadySent(day))
            }
            Answer::Taken(day) => {
                state.foreign = Some(Foreign {
                    day: day.clone(),
                    at: now,
                });
                anyhow::bail!(
                    "the server already has a copy of {day} that this computer did not send"
                )
            }
        }
    }

    fn built(&self, state: &mut State, config: &Config, now: i64) -> anyhow::Result<Built> {
        let copy = self.copy_path();
        if let Some(built) = &state.built
            && built.day == day(now)
            && copy.is_file()
            && digest(&copy)? == built.sha256
        {
            return Ok(built.clone());
        }
        let selection = self.select(config)?;
        ensure!(
            selection.threads() > 0,
            "the chosen projects have no threads in T3"
        );
        let work = self.fresh_work()?;
        let part = self.path("new.age");
        remove_if_present(&part)?;
        let built = build(selection, &config.public_key()?, &work, &part, now);
        remove_if_present(&work)?;
        if built.is_err() {
            remove_if_present(&part)?;
        }
        let built = built?;
        std::fs::rename(&part, &copy)?;
        state.built = Some(built.clone());
        state.save(&self.state_path())?;
        Ok(built)
    }

    fn fresh_work(&self) -> anyhow::Result<PathBuf> {
        let work = self.path("work");
        remove_if_present(&work)?;
        create_private_directory(&work)?;
        Ok(work)
    }

    pub fn check_key(&self, key: &PrivateKey) -> anyhow::Result<Option<Manifest>> {
        self.required_config()?;
        let copy = self.copy_path();
        if copy.is_file() {
            return check(&copy, key).map(Some);
        }
        check(&self.probe_path(), key).map(|_| None)
    }
}

#[must_use]
pub fn megabytes(bytes: u64) -> String {
    format!("{}.{} MB", bytes / 1_000_000, bytes % 1_000_000 / 100_000)
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;
    use crate::restore::unpack;
    use crate::testing::Mac;

    const NOON: i64 = 1_772_366_400;
    const DAY: i64 = 86_400;

    struct Setup {
        mac: Mac,
        backup: Backup,
        key: PrivateKey,
    }

    impl Setup {
        fn new() -> Self {
            let mac = Mac::new();
            let app = mac.project("app");
            mac.project("private");
            mac.thread("app", "t1", "First", &[("claudeAgent", "aa-1")]);
            mac.thread("private", "t2", "Hidden", &[("claudeAgent", "aa-2")]);
            mac.write("claude/projects/-app/aa-1.jsonl", "{\"line\":1}\n{\"half");
            mac.write("claude/projects/-private/aa-2.jsonl", "private\n");
            let mut backup = mac.backup();
            backup.ssh = mac.path("ssh");
            let key = PrivateKey::generate();
            assert!(backup.add_project(&app).is_err(), "init comes first");
            backup.init(&key.public()).expect("init");
            backup.add_project(&app).expect("project");
            assert!(backup.ready().is_err());
            let server = Server::new("192.0.2.27", "ssh-ed25519 AAAA").expect("server");
            backup.set_server(server).expect("server");
            backup.ready().expect("ready");
            let setup = Self { mac, backup, key };
            setup.server("cat > received; echo stored 2026-03-01");
            setup
        }

        fn server(&self, script: &str) {
            let folder = self.mac.path("").display().to_string();
            let text = format!(
                "#!/bin/sh\nPATH=/usr/bin:/bin; cd '{folder}'; echo call >> calls\nread -r header; echo \"$header\" >> headers; echo send\n{script}\n"
            );
            self.mac.write("ssh", text);
            let mode = std::fs::Permissions::from_mode(0o700);
            std::fs::set_permissions(self.mac.path("ssh"), mode).expect("mode");
        }

        fn lines(&self, name: &str) -> Vec<String> {
            let text = std::fs::read_to_string(self.mac.path(name)).unwrap_or_default();
            text.lines().map(str::to_owned).collect()
        }
    }

    #[test]
    fn a_copy_comes_back_whole_and_holds_nothing_else() {
        let setup = Setup::new();
        let outcome = setup.backup.now(NOON).expect("now");
        assert!(matches!(outcome, Outcome::Sent(built) if built.threads == 1));
        let target = setup.mac.path("restored");
        let received = setup.mac.path("received");
        let manifest = unpack(&received, &setup.key, &target).expect("restore");
        let session = std::fs::read_to_string(target.join("claude/projects/-app/aa-1.jsonl"));
        assert_eq!(session.expect("session"), "{\"line\":1}\n");
        assert_eq!(manifest.projects[0].threads[0].title, "First");
        let text = serde_json::to_string(&manifest).expect("text");
        for foreign in ["Hidden", "aa-2", "never-copy-this", "private"] {
            assert!(!text.contains(foreign), "{foreign}");
        }
        let encrypted = std::fs::read(&received).expect("read");
        assert!(!encrypted.windows(4).any(|part| part == b"line"));
        assert!(unpack(&received, &PrivateKey::generate(), &setup.mac.path("no")).is_err());
        assert!(!setup.backup.path("work").exists());
    }

    #[test]
    fn a_second_run_on_one_day_sends_nothing() {
        let setup = Setup::new();
        setup.backup.now(NOON).expect("now");
        let again = setup.backup.now(NOON + 60).expect("again");
        assert_eq!(again, Outcome::AlreadySent("2026-03-01".to_owned()));
        assert_eq!(setup.lines("calls").len(), 1);
        setup.server("cat > received; echo stored 2026-03-02");
        setup.backup.now(NOON + DAY).expect("next day");
        assert_eq!(setup.lines("calls").len(), 2);
    }

    #[test]
    fn a_lost_answer_repeats_the_same_copy() {
        let setup = Setup::new();
        setup.server("cat > received");
        assert!(setup.backup.now(NOON).is_err());
        let state = setup.backup.state().expect("state");
        assert!(state.complaints(NOON)[0].contains("connection broke"));
        setup
            .mac
            .write("claude/projects/-app/aa-1.jsonl", "{\"line\":2}\n");
        setup.server("cat > received; echo stored 2026-03-01");
        setup.backup.now(NOON + 3600).expect("again");
        let headers = setup.lines("headers");
        assert_eq!(headers[0], headers[1]);
        assert!(setup.backup.state().expect("state").failure.is_none());
    }

    #[test]
    fn a_day_taken_by_somebody_else_is_reported_for_a_week() {
        let setup = Setup::new();
        setup.server("echo taken 2026-03-01");
        setup.mac.write(
            "ssh",
            setup.lines("ssh").join("\n").replace("; echo send", ""),
        );
        assert!(setup.backup.now(NOON).is_err());
        let state = setup.backup.state().expect("state");
        assert!(!state.is_due(NOON + 3600));
        setup.server("cat > received; echo stored 2026-03-02");
        setup.backup.now(NOON + DAY).expect("next day");
        let complaints = setup.backup.state().expect("state").complaints(NOON + DAY);
        assert!(complaints[0].contains("somebody else"), "{complaints:?}");
        assert!(
            setup
                .backup
                .state()
                .expect("state")
                .complaints(NOON + 8 * DAY)
                .len()
                < 2
        );
    }

    #[test]
    fn the_saved_key_can_be_checked_before_and_after_the_first_copy() {
        let setup = Setup::new();
        let wrong = PrivateKey::generate();
        assert_eq!(setup.backup.check_key(&setup.key).expect("probe"), None);
        assert!(setup.backup.check_key(&wrong).is_err());
        setup.backup.now(NOON).expect("now");
        let checked = setup.backup.check_key(&setup.key).expect("copy");
        assert_eq!(checked.expect("manifest").files.len(), 1);
        assert!(setup.backup.check_key(&wrong).is_err());
        setup.backup.init(&wrong.public()).expect("new key");
        assert_eq!(setup.backup.check_key(&wrong).expect("probe"), None);
        assert_eq!(
            setup
                .backup
                .config()
                .expect("config")
                .expect("some")
                .projects
                .len(),
            1
        );
    }

    #[test]
    fn a_plan_names_what_is_left_out_and_sends_nothing() {
        let setup = Setup::new();
        setup
            .mac
            .thread("app", "t3", "Lost", &[("claudeAgent", "aa-3")]);
        let plan = setup.backup.plan().expect("plan");
        for part in [
            "First",
            "2 threads",
            "not chosen: ",
            "thread t3: no claude session",
        ] {
            assert!(plan.contains(part), "{part} in {plan}");
        }
        assert!(!plan.contains("Hidden"));
        assert!(setup.lines("calls").is_empty() && !setup.backup.copy_path().exists());
    }

    #[test]
    fn an_empty_choice_is_an_error() {
        let setup = Setup::new();
        setup
            .mac
            .sql("UPDATE orchestration_v2_projection_threads SET deleted_at = 'x'");
        assert!(setup.backup.now(NOON).is_err());
        assert!(setup.lines("calls").is_empty());
        let app = setup.mac.path("app");
        setup.backup.remove_project(&app).expect("remove");
        assert!(setup.backup.remove_project(&app).is_err());
        assert!(setup.backup.add_project(&setup.mac.path("claude")).is_err());
    }
}
