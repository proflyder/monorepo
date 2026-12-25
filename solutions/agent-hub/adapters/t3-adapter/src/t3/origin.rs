use std::fmt;
use std::str::FromStr;

use reqwest::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the T3 Code address must be http://127.0.0.1:<port> or http://[::1]:<port>")]
pub struct OriginError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin(String);

impl Origin {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn at(&self, path: &str) -> String {
        format!("{}{path}", self.0)
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for Origin {
    type Err = OriginError;

    fn from_str(text: &str) -> Result<Self, OriginError> {
        let url = Url::parse(text).map_err(|_| OriginError)?;
        let loopback = matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
        let bare = url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none();
        if url.scheme() != "http" || !loopback || !bare {
            return Err(OriginError);
        }
        Ok(Self(url.origin().ascii_serialization()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_bare_loopback_address_gets_the_token() {
        let origin: Origin = "http://127.0.0.1:3773/".parse().expect("origin");
        assert_eq!(origin.at("/mcp"), "http://127.0.0.1:3773/mcp");
        assert!("http://[::1]:3773".parse::<Origin>().is_ok());
        for text in [
            "https://127.0.0.1:3773",
            "http://192.0.2.1:3773",
            "http://localhost:3773",
            "http://127.0.0.1.example.com",
            "http://user@127.0.0.1:3773",
            "http://127.0.0.1:3773/path",
            "http://127.0.0.1:3773/?a=b",
            "127.0.0.1:3773",
            "",
        ] {
            assert_eq!(text.parse::<Origin>(), Err(OriginError), "{text}");
        }
    }
}
