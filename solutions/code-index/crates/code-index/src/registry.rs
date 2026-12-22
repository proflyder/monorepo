use std::collections::BTreeMap;
use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::failure::{Failure, NOT_INDEXED, Result};
use crate::home::{Home, Lock, create_dir, replace_file};

pub const VERSION: u64 = 1;
const MAX_ID: usize = 40;
const WAIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ProjectId(String);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub root: PathBuf,
    pub common_dir: PathBuf,
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    version: u64,
    pub projects: BTreeMap<ProjectId, Project>,
}

#[derive(Deserialize)]
struct Versioned {
    version: u64,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            version: VERSION,
            projects: BTreeMap::new(),
        }
    }
}

impl ProjectId {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn from_root(root: &Path) -> Result<Self> {
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        let mut id = String::new();
        for char in name.chars() {
            if char.is_ascii_alphanumeric() {
                id.push(char.to_ascii_lowercase());
            } else if !id.is_empty() && !id.ends_with('-') {
                id.push('-');
            }
        }
        id.truncate(MAX_ID);
        Self::try_from(id.trim_end_matches('-').to_owned()).map_err(|_| {
            Failure::usage(format!(
                "no project id can be made from the directory name {name:?}; choose one with --id"
            ))
        })
    }
}

impl TryFrom<String> for ProjectId {
    type Error = String;

    fn try_from(id: String) -> std::result::Result<Self, String> {
        let is_valid = (1..=MAX_ID).contains(&id.len())
            && !id.starts_with('-')
            && id
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'));
        if is_valid {
            Ok(Self(id))
        } else {
            Err(format!(
                "invalid project id {id:?}: use 1 to {MAX_ID} characters a-z, 0-9 and '-', not starting with '-'"
            ))
        }
    }
}

impl std::str::FromStr for ProjectId {
    type Err = String;

    fn from_str(id: &str) -> std::result::Result<Self, String> {
        id.to_owned().try_into()
    }
}

impl From<ProjectId> for String {
    fn from(id: ProjectId) -> Self {
        id.0
    }
}

impl fmt::Display for ProjectId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Registry {
    pub fn load(home: &Home) -> Result<Self> {
        let path = home.registry();
        let text = match std::fs::read(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(Failure::io(&path)(error)),
        };
        let damaged = |reason: &str| {
            Failure::failed(format!(
                "registry {} is damaged: {reason}; fix it, or move it away and register the projects again",
                path.display()
            ))
        };
        let Versioned { version } =
            serde_json::from_slice(&text).map_err(|error| damaged(&error.to_string()))?;
        if version > VERSION {
            return Err(Failure::failed(format!(
                "registry {} has version {version}, this program knows {VERSION}; install a newer code-index",
                path.display()
            )));
        }
        if version != VERSION {
            return Err(damaged("unknown version"));
        }
        let registry: Self =
            serde_json::from_slice(&text).map_err(|error| damaged(&error.to_string()))?;
        for (id, project) in &registry.projects {
            if !project.root.is_absolute() || !project.common_dir.is_absolute() {
                return Err(damaged(&format!("project {id} has a relative path")));
            }
        }
        Ok(registry)
    }

    pub fn update<T>(home: &Home, change: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        create_dir(home.dir()).map_err(Failure::io(home.dir()))?;
        let _lock = Lock::take(&home.registry_lock(), WAIT)?;
        let before = Self::load(home)?;
        let mut after = before.clone();
        let result = change(&mut after)?;
        if after != before {
            let path = home.registry();
            let mut text = serde_json::to_vec_pretty(&after)
                .map_err(|error| Failure::failed(format!("cannot write the registry: {error}")))?;
            text.push(b'\n');
            replace_file(&path, &text).map_err(Failure::io(&path))?;
        }
        Ok(result)
    }

    pub fn get(&self, id: &ProjectId) -> Result<&Project> {
        self.projects.get(id).ok_or_else(|| self.unknown(id))
    }

    pub fn get_mut(&mut self, id: &ProjectId) -> Result<&mut Project> {
        let unknown = self.unknown(id);
        self.projects.get_mut(id).ok_or(unknown)
    }

    fn unknown(&self, id: &ProjectId) -> Failure {
        let known: Vec<&str> = self.projects.keys().map(ProjectId::as_str).collect();
        let known = if known.is_empty() {
            "nothing".to_owned()
        } else {
            known.join(", ")
        };
        Failure {
            code: NOT_INDEXED,
            message: format!("project {id} is not registered; registered: {known}"),
        }
    }

    pub fn owner_of(&self, common_dir: &Path) -> Option<(&ProjectId, &Project)> {
        self.projects
            .iter()
            .find(|(_, project)| project.common_dir == common_dir)
    }
}
