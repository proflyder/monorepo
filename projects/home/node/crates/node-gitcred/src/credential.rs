use home_secret::Secret;

use crate::repository::Repository;

pub const MAX_REQUEST: usize = 4 * 1024;
pub const REFUSAL: &str = "quit=1\n\n";
const HOST: &str = "github.com";
const USERNAME: &str = "x-access-token";

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RequestError {
    #[error("request is malformed")]
    Malformed,
    #[error("request is longer than allowed")]
    TooLong,
    #[error("only https is supported")]
    Protocol,
    #[error("only github.com is supported")]
    Host,
    #[error("request names no repository")]
    Repository,
}

pub fn parse(input: &[u8]) -> Result<Repository, RequestError> {
    if input.len() > MAX_REQUEST {
        return Err(RequestError::TooLong);
    }
    let text = std::str::from_utf8(input).map_err(|_| RequestError::Malformed)?;
    let (mut protocol, mut host, mut path) = (None, None, None);
    for line in text.lines().take_while(|line| !line.is_empty()) {
        let (key, value) = line.split_once('=').ok_or(RequestError::Malformed)?;
        let slot = match key {
            "protocol" => &mut protocol,
            "host" => &mut host,
            "path" => &mut path,
            _ => continue,
        };
        if slot.replace(value).is_some() {
            return Err(RequestError::Malformed);
        }
    }
    if protocol != Some("https") {
        return Err(RequestError::Protocol);
    }
    if host != Some(HOST) {
        return Err(RequestError::Host);
    }
    let path = path.ok_or(RequestError::Repository)?;
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    Repository::parse(path).map_err(|_| RequestError::Repository)
}

#[must_use]
pub fn answer(token: &Secret, expires_at: i64) -> Secret {
    Secret::new(format!(
        "username={USERNAME}\npassword={}\npassword_expiry_utc={expires_at}\n\n",
        token.expose()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_git_request_names_its_repository() {
        for path in [
            "Owner/name.git",
            "owner/name",
            "owner/name/",
            "owner/name.git/",
        ] {
            let input = format!(
                "capability[]=authtype\nprotocol=https\nhost=github.com\npath={path}\nwwwauth[]=Basic\n\n"
            );
            assert_eq!(
                parse(input.as_bytes()).expect("repository").to_string(),
                "owner/name"
            );
        }
    }

    #[test]
    fn other_requests_are_refused() {
        for (input, expected) in [
            ("", RequestError::Protocol),
            (
                "protocol=http\nhost=github.com\npath=a/b\n",
                RequestError::Protocol,
            ),
            (
                "protocol=https\nhost=github.com.evil.net\npath=a/b\n",
                RequestError::Host,
            ),
            (
                "protocol=https\nhost=github.com:8443\npath=a/b\n",
                RequestError::Host,
            ),
            (
                "protocol=https\nhost=github.com\n",
                RequestError::Repository,
            ),
            (
                "protocol=https\nhost=github.com\npath=a/b/c\n",
                RequestError::Repository,
            ),
            (
                "protocol=https\nhost=github.com\npath=a/b\npath=c/d\n",
                RequestError::Malformed,
            ),
            ("protocol\n", RequestError::Malformed),
            (
                "protocol=https\n\nhost=github.com\npath=a/b\n",
                RequestError::Host,
            ),
        ] {
            assert_eq!(parse(input.as_bytes()), Err(expected), "{input:?}");
        }
        assert_eq!(parse(&[0xff]), Err(RequestError::Malformed));
        assert_eq!(
            parse(&vec![b'a'; MAX_REQUEST + 1]),
            Err(RequestError::TooLong)
        );
    }

    #[test]
    fn the_answer_has_an_expiry_and_hides_in_debug_output() {
        let answer = answer(&Secret::new("ghs_value"), 1_900_000_000);
        assert_eq!(
            answer.expose(),
            "username=x-access-token\npassword=ghs_value\npassword_expiry_utc=1900000000\n\n"
        );
        assert!(!format!("{answer:?}").contains("ghs_value"));
    }
}
