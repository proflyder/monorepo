use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use tempfile::TempDir;

pub struct Lab {
    dir: TempDir,
    root: PathBuf,
}

pub struct Ran {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Lab {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        Self { dir, root }
    }

    pub fn with(project: &str, files: &[(&str, &str)]) -> Self {
        let lab = Self::new();
        lab.project(project, files);
        lab
    }

    pub fn project(&self, name: &str, files: &[(&str, &str)]) {
        self.repo(name, files);
        self.ok(name, &["project", "add"]);
    }

    pub fn repo(&self, name: &str, files: &[(&str, &str)]) {
        std::fs::create_dir_all(self.path(name)).unwrap();
        self.git(name, &["init", "-q"]);
        for (path, text) in files {
            self.write(&format!("{name}/{path}"), text);
        }
        self.git(name, &["add", "-A"]);
        self.git(name, &["commit", "-q", "--allow-empty", "-m", "start"]);
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    pub fn home(&self) -> PathBuf {
        self.path("home")
    }

    pub fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        let path = self.path(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    pub fn git(&self, place: &str, arguments: &[&str]) {
        let output = Command::new("git")
            .current_dir(self.path(place))
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(arguments)
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "git {arguments:?}: {errors}");
    }

    pub fn command(&self, place: &str, arguments: &[&str]) -> Command {
        self.wrapped(place, &[], arguments)
    }

    pub fn wrapped(&self, place: &str, wrapper: &[&str], arguments: &[&str]) -> Command {
        let program = program();
        let mut line = wrapper.iter().map(Path::new).chain([program.as_path()]);
        let mut command = Command::new(line.next().unwrap());
        command
            .args(line)
            .args(arguments)
            .current_dir(self.path(place))
            .env("CODE_INDEX_HOME", self.home())
            .env_remove("CODE_INDEX_THREADS")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    pub fn run(&self, place: &str, arguments: &[&str]) -> Ran {
        ran(self.command(place, arguments).output().unwrap())
    }

    pub fn ok(&self, place: &str, arguments: &[&str]) -> String {
        let ran = self.run(place, arguments);
        assert_eq!(ran.code, 0, "{arguments:?}: {}{}", ran.out, ran.err);
        ran.out
    }

    pub fn fails(&self, place: &str, arguments: &[&str], code: i32) -> String {
        let ran = self.run(place, arguments);
        assert_eq!(ran.code, code, "{arguments:?}: {}{}", ran.out, ran.err);
        assert_eq!(ran.out, "", "{arguments:?}");
        ran.err
    }

    pub fn files(&self, project: &str) -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        let Ok(entries) = std::fs::read_dir(self.home().join("projects").join(project)) else {
            return files;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().into_string().unwrap();
            if name != "lock"
                && let Ok(bytes) = std::fs::read(entry.path())
            {
                files.insert(name, bytes);
            }
        }
        files
    }

    pub fn names(&self, project: &str) -> Vec<String> {
        self.files(project).into_keys().collect()
    }

    pub fn segment(&self, project: &str) -> PathBuf {
        let names = self.names(project);
        assert_eq!(names.len(), 1, "{names:?}");
        self.home().join("projects").join(project).join(&names[0])
    }

    pub fn make_segment_old(&self, project: &str) {
        let file = File::options()
            .write(true)
            .open(self.segment(project))
            .unwrap();
        file.set_modified(std::time::SystemTime::now() - Duration::from_mins(1))
            .unwrap();
    }

    pub fn wait_for(&self, project: &str, is_ready: impl Fn(&[String]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let names = self.names(project);
            if is_ready(&names) {
                return;
            }
            assert!(Instant::now() < deadline, "{names:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let Ok(projects) = std::fs::read_dir(self.dir.path().join("home/projects")) else {
            return;
        };
        for project in projects.flatten() {
            if let Ok(lock) = File::open(project.path().join("lock")) {
                drop(lock.lock());
            }
        }
    }
}

pub fn program() -> PathBuf {
    let path = std::env::var_os("CARGO_BIN_EXE_code-index").expect("CARGO_BIN_EXE_code-index");
    PathBuf::from(path).canonicalize().unwrap()
}

pub fn ran(output: Output) -> Ran {
    Ran {
        code: output.status.code().unwrap_or(-1),
        out: String::from_utf8(output.stdout).unwrap(),
        err: String::from_utf8(output.stderr).unwrap(),
    }
}

pub fn found(output: &str) -> Vec<&str> {
    let mut paths = Vec::new();
    for line in output.lines() {
        if let Some((path, _)) = line.split_once(':')
            && line.len() > path.len() + 1
            && !paths.contains(&path)
        {
            paths.push(path);
        }
    }
    paths
}
