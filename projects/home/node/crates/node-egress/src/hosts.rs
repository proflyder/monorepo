use std::fmt;
use std::str::FromStr;

use serde::Deserialize;

const MAX_NAME: usize = 253;
const MAX_LABEL: usize = 63;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("not a lower-case DNS name with at least two labels")]
pub struct InvalidHost;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostName(String);

impl HostName {
    pub fn parse(text: &str) -> Result<Self, InvalidHost> {
        let name = text.to_ascii_lowercase();
        let labels = || name.split('.');
        let numeric_end = labels()
            .next_back()
            .is_some_and(|label| label.starts_with(|first: char| first.is_ascii_digit()));
        if name.len() > MAX_NAME || labels().count() < 2 || numeric_end || !labels().all(is_label) {
            return Err(InvalidHost);
        }
        Ok(Self(name))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HostName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

fn is_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= MAX_LABEL
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub enum HostPattern {
    Exact(HostName),
    Below(HostName),
}

impl FromStr for HostPattern {
    type Err = InvalidHost;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.bytes().any(|byte| byte.is_ascii_uppercase()) {
            return Err(InvalidHost);
        }
        text.strip_prefix("*.").map_or_else(
            || HostName::parse(text).map(Self::Exact),
            |parent| HostName::parse(parent).map(Self::Below),
        )
    }
}

impl TryFrom<String> for HostPattern {
    type Error = InvalidHost;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl HostPattern {
    #[must_use]
    pub fn matches(&self, host: &HostName) -> bool {
        match self {
            Self::Exact(name) => name == host,
            Self::Below(parent) => host
                .as_str()
                .strip_suffix(parent.as_str())
                .is_some_and(|rest| rest.len() > 1 && rest.ends_with('.')),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct AllowList(Vec<HostPattern>);

impl AllowList {
    #[must_use]
    pub const fn new(patterns: Vec<HostPattern>) -> Self {
        Self(patterns)
    }

    #[must_use]
    pub fn allows(&self, host: &HostName) -> bool {
        self.0.iter().any(|pattern| pattern.matches(host))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(patterns: &[&str]) -> AllowList {
        AllowList::new(
            patterns
                .iter()
                .map(|text| text.parse().expect("pattern"))
                .collect(),
        )
    }

    fn allows(patterns: &[&str], host: &str) -> bool {
        list(patterns).allows(&HostName::parse(host).expect("host"))
    }

    #[test]
    fn exact_and_subdomain_patterns_match_only_what_they_say() {
        assert!(allows(&["api.example.com"], "api.example.com"));
        assert!(allows(&["api.example.com"], "API.Example.COM"));
        assert!(!allows(&["api.example.com"], "x.api.example.com"));
        assert!(!allows(&["api.example.com"], "example.com"));
        assert!(allows(&["*.example.com"], "a.example.com"));
        assert!(allows(&["*.example.com"], "a.b.example.com"));
        assert!(!allows(&["*.example.com"], "example.com"));
        assert!(!allows(&["*.example.com"], "evilexample.com"));
        assert!(!allows(&["*.example.com"], "example.com.evil.net"));
        assert!(!allows(&[], "example.com"));
    }

    #[test]
    fn addresses_and_malformed_names_are_not_hosts() {
        for text in [
            "",
            ".",
            "localhost",
            "10.0.0.1",
            "2130706433",
            "0x7f.0.0.1",
            "1.2.3.0x4",
            "[::1]",
            "::1",
            "example.com.",
            ".example.com",
            "a..b",
            "-a.com",
            "a-.com",
            "a_b.com",
            "a b.com",
            "a.com\r\nx",
            "ex\u{e4}mple.com",
        ] {
            assert_eq!(HostName::parse(text), Err(InvalidHost), "{text:?}");
        }
        assert!(HostName::parse(&format!("{}.com", "a".repeat(64))).is_err());
        assert!(HostName::parse(&format!("{}com", "a.".repeat(126))).is_err());
    }

    #[test]
    fn wide_patterns_are_refused() {
        for text in [
            "*",
            "*.",
            "*.com",
            "a.*.com",
            "**.example.com",
            "Example.com",
        ] {
            assert!(text.parse::<HostPattern>().is_err(), "{text}");
        }
    }
}
