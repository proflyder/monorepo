use std::fmt;

use serde::Deserialize;

const MAX_OWNER: usize = 39;
const MAX_NAME: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("not a lower-case owner/name of a GitHub repository")]
pub struct InvalidRepository;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct Repository {
    owner: String,
    name: String,
}

impl Repository {
    pub fn parse(text: &str) -> Result<Self, InvalidRepository> {
        let text = text.to_ascii_lowercase();
        let (owner, name) = text.split_once('/').ok_or(InvalidRepository)?;
        let owner_is_valid = (1..=MAX_OWNER).contains(&owner.len())
            && !owner.starts_with('-')
            && owner
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        let name_is_valid = (1..=MAX_NAME).contains(&name.len())
            && !name.starts_with('.')
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte));
        if !owner_is_valid || !name_is_valid {
            return Err(InvalidRepository);
        }
        Ok(Self {
            owner: owner.to_owned(),
            name: name.to_owned(),
        })
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl TryFrom<String> for Repository {
    type Error = InvalidRepository;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text)
    }
}

impl fmt::Display for Repository {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}/{}", self.owner, self.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_compared_without_case() {
        assert_eq!(
            Repository::parse("Owner/Project.rs"),
            Repository::parse("owner/project.RS")
        );
    }

    #[test]
    fn anything_but_owner_and_name_is_refused() {
        for text in [
            "",
            "owner",
            "owner/",
            "/name",
            "owner/name/extra",
            "owner/..",
            "owner/.git",
            "-owner/name",
            "own_er/name",
            "owner/na me",
            "owner/name?x=1",
            "owner/name%2f",
            "owner/name\n",
        ] {
            assert!(Repository::parse(text).is_err(), "{text:?}");
        }
        assert!(Repository::parse(&format!("{}/x", "a".repeat(40))).is_err());
        assert!(Repository::parse(&format!("x/{}", "a".repeat(101))).is_err());
    }
}
