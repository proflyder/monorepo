use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

use super::fingerprint::{Clock, Fingerprint};
use super::{Source, walk};
use crate::error::{Error, Result};

#[derive(Debug)]
pub(super) struct GitDirs {
    pub(super) own: PathBuf,
    pub(super) common: PathBuf,
}

impl GitDirs {
    pub(super) fn find(root: &Path) -> Result<Self> {
        let entry = root.join(".git");
        let own = if entry.is_dir() {
            entry
        } else {
            let link =
                std::fs::read_to_string(&entry).map_err(|_| Error::NotGit(root.to_path_buf()))?;
            let target = link
                .strip_prefix("gitdir:")
                .ok_or_else(|| Error::NotGit(root.to_path_buf()))?;
            root.join(target.trim())
        };
        if !own.join("HEAD").is_file() {
            return Err(Error::NotGit(root.to_path_buf()));
        }
        let common = std::fs::read_to_string(own.join("commondir"))
            .map_or_else(|_| own.clone(), |path| own.join(path.trim()));
        Ok(Self { own, common })
    }

    fn index(&self) -> PathBuf {
        self.own.join("index")
    }

    fn exclude(&self) -> PathBuf {
        self.common.join("info/exclude")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rules {
    pub(crate) ignore_case: bool,
    pub(crate) excludes_file: String,
    pub(crate) files: Vec<(String, Fingerprint)>,
    pub(crate) index: Fingerprint,
    pub(crate) tracked_ignored: Vec<String>,
}

impl Rules {
    pub(super) fn read(source: &Source, clock: Clock) -> Result<Self> {
        let index = clock.settle(Fingerprint::of_target(&source.git.index()));
        let config = Config::read(&source.root)?;
        let mut paths = config.files;
        paths.push(text(&source.git.exclude()));
        paths.push(text(&source.git.common.join("config")));
        paths.extend(default_config_files());
        paths.push(config.excludes_file.clone());
        paths.sort_unstable();
        paths.dedup();
        paths.retain(|path| !path.is_empty());
        let files = paths
            .into_iter()
            .map(|path| {
                let fingerprint = clock.settle(Fingerprint::of_target(&source.root.join(&path)));
                (path, fingerprint)
            })
            .collect();
        Ok(Self {
            ignore_case: config.ignore_case,
            excludes_file: config.excludes_file,
            files,
            index,
            tracked_ignored: tracked_ignored(source)?,
        })
    }

    pub(super) fn are_current(&self, source: &Source) -> bool {
        self.files
            .iter()
            .all(|(path, known)| Fingerprint::of_target(&source.root.join(path)) == *known)
    }

    pub(super) fn index_is_current(&self, source: &Source) -> bool {
        Fingerprint::of_target(&source.git.index()) == self.index
    }

    pub(super) fn base_level(&self, source: &Source) -> Arc<Level> {
        let global = Arc::new(Level {
            parent: None,
            prefix: 0,
            rules: self.parse(Path::new(&self.excludes_file)),
        });
        Arc::new(Level {
            parent: Some(global),
            prefix: 0,
            rules: self.parse(&source.git.exclude()),
        })
    }

    pub(super) fn parse(&self, path: &Path) -> Gitignore {
        let mut builder = GitignoreBuilder::new("");
        if path.as_os_str().is_empty() || builder.case_insensitive(self.ignore_case).is_err() {
            return Gitignore::empty();
        }
        drop(builder.add(path));
        builder.build().unwrap_or_else(|_| Gitignore::empty())
    }
}

#[derive(Debug)]
pub(super) struct Level {
    pub(super) parent: Option<Arc<Self>>,
    pub(super) prefix: usize,
    pub(super) rules: Gitignore,
}

impl Level {
    pub(super) fn ignores(&self, path: &str, is_dir: bool) -> bool {
        let mut level = Some(self);
        while let Some(current) = level {
            let matched = current.rules.matched(&path[current.prefix..], is_dir);
            if !matched.is_none() {
                return matched.is_ignore();
            }
            level = current.parent.as_deref();
        }
        false
    }
}

pub(super) fn tracked_ignored(source: &Source) -> Result<Vec<String>> {
    let arguments = [
        "ls-files",
        "-z",
        "--cached",
        "--ignored",
        "--exclude-standard",
    ];
    let output = git(&source.root, "ls-files", &arguments)?;
    let mut paths: Vec<String> = output
        .split(|byte| *byte == 0)
        .filter_map(|path| std::str::from_utf8(path).ok())
        .filter(|path| !path.is_empty() && walk::reason(source, path).is_none())
        .map(String::from)
        .collect();
    paths.sort_unstable();
    paths.dedup();
    Ok(paths)
}

#[derive(Default)]
struct Config {
    ignore_case: bool,
    excludes_file: String,
    files: Vec<String>,
}

impl Config {
    fn read(root: &Path) -> Result<Self> {
        let arguments = ["config", "--null", "--show-origin", "--includes", "--list"];
        let output = git(root, "config", &arguments)?;
        let mut config = Self {
            excludes_file: default_excludes_file(),
            ..Self::default()
        };
        let output = String::from_utf8_lossy(&output);
        let mut fields = output.split('\0');
        while let (Some(origin), Some(entry)) = (fields.next(), fields.next()) {
            if let Some(path) = origin.strip_prefix("file:")
                && !config.files.iter().any(|known| known == path)
            {
                config.files.push(path.to_owned());
            }
            let (key, value) = entry.split_once('\n').unwrap_or((entry, "true"));
            match key {
                "core.ignorecase" => {
                    config.ignore_case = matches!(
                        value.to_ascii_lowercase().as_str(),
                        "true" | "yes" | "on" | "1"
                    );
                }
                "core.excludesfile" => config.excludes_file = expand_home(value),
                _ => {}
            }
        }
        Ok(config)
    }
}

fn home() -> Option<PathBuf> {
    std::env::home_dir()
}

fn xdg_git() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(".config")))
        .map(|config| config.join("git"))
}

fn default_excludes_file() -> String {
    xdg_git().map_or_else(String::new, |git| text(&git.join("ignore")))
}

fn default_config_files() -> impl Iterator<Item = String> {
    let user = home().map(|home| home.join(".gitconfig"));
    let xdg = xdg_git().map(|git| git.join("config"));
    user.into_iter().chain(xdg).map(|path| text(&path))
}

fn expand_home(path: &str) -> String {
    match (path.strip_prefix("~/"), home()) {
        (Some(rest), Some(home)) => text(&home.join(rest)),
        _ => path.to_owned(),
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn git(root: &Path, command: &'static str, arguments: &[&str]) -> Result<Vec<u8>> {
    let mut process = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            process.env_remove(&name);
        }
    }
    let output = process
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(arguments)
        .output()
        .map_err(|error| Error::Git {
            command,
            message: error.to_string(),
        })?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    Err(Error::Git {
        command,
        message: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    })
}
