use std::fmt;
use std::path::Path;
use std::str::FromStr;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::system::remove_if_present;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a version is MAJOR.MINOR.PATCH")]
pub struct InvalidVersion;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version(u32, u32, u32);

impl FromStr for Version {
    type Err = InvalidVersion;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.split('.').map(|part| {
            let plain = part.bytes().all(|byte| byte.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'));
            plain
                .then(|| part.parse().ok())
                .flatten()
                .ok_or(InvalidVersion)
        });
        let mut next = || parts.next().unwrap_or(Err(InvalidVersion));
        let version = Self(next()?, next()?, next()?);
        match parts.next() {
            None => Ok(version),
            Some(_) => Err(InvalidVersion),
        }
    }
}

impl TryFrom<String> for Version {
    type Error = InvalidVersion;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<Version> for String {
    fn from(version: Version) -> Self {
        version.to_string()
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.0, self.1, self.2)
    }
}

pub fn linked(link: &Path) -> anyhow::Result<Option<Version>> {
    match std::fs::read_link(link) {
        Ok(target) => target
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.parse().ok())
            .map(Some)
            .context("the current version link is damaged"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("cannot read the current version link"),
    }
}

pub fn keep_only(versions: &Path, kept: &[Version]) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(versions)? {
        let entry = entry?;
        if !kept
            .iter()
            .any(|version| entry.file_name() == version.to_string().as_str())
        {
            remove_if_present(&entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_ordered_as_numbers() {
        let parse = |text: &str| text.parse::<Version>().expect("version");
        assert!(parse("0.10.0") > parse("0.9.12"));
        assert_eq!(parse("1.2.3").to_string(), "1.2.3");
    }

    #[test]
    fn other_text_is_not_a_version() {
        for text in [
            "", "1", "1.2", "1.2.3.4", "v1.2.3", "1.2.x", "1..3", "01.2.3", "../1.2.3", "1.2.3/",
            "+1.2.3",
        ] {
            assert_eq!(text.parse::<Version>(), Err(InvalidVersion), "{text}");
        }
    }
}
