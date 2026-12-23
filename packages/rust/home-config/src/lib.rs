use std::fmt;
use std::net::SocketAddr;
use std::time::Duration;

use clap::builder::RangedU64ValueParser;
use home_secret::Secret;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("{name}: {detail}")]
    Invalid { name: String, detail: String },
    #[error("{name}_FILE: cannot read the secret file: {kind}")]
    SecretFile {
        name: String,
        kind: std::io::ErrorKind,
    },
    #[error("{name}_FILE: secret is empty")]
    EmptySecret { name: String },
    #[error("{name} or {name}_FILE is required")]
    Missing { name: String },
}

pub fn secret_from_env(name: &str) -> Result<Secret, ConfigError> {
    secret_from(
        name,
        &|key| std::env::var_os(key).map(|value| value.to_string_lossy().into_owned()),
        &|path| std::fs::read(path),
    )
}

pub fn secret_from(
    name: &str,
    getenv: &dyn Fn(&str) -> Option<String>,
    read_file: &dyn Fn(&str) -> std::io::Result<Vec<u8>>,
) -> Result<Secret, ConfigError> {
    let set = |key: &str| {
        getenv(key)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let Some(path) = set(&format!("{name}_FILE")) else {
        return set(name)
            .map(Secret::new)
            .ok_or_else(|| ConfigError::Missing {
                name: name.to_owned(),
            });
    };
    let data = read_file(&path).map_err(|error| ConfigError::SecretFile {
        name: name.to_owned(),
        kind: error.kind(),
    })?;
    let text = String::from_utf8_lossy(&data);
    let value = text.trim();
    if value.is_empty() {
        return Err(ConfigError::EmptySecret {
            name: name.to_owned(),
        });
    }
    Ok(Secret::new(value))
}

pub fn parse_listen(value: &str) -> Result<SocketAddr, String> {
    value
        .parse()
        .map_err(|_| "expected a numeric host:port listen address".to_owned())
}

pub fn parse_duration_seconds(value: &str) -> Result<Duration, String> {
    let seconds: u64 = value
        .parse()
        .map_err(|_| "expected a whole number of seconds".to_owned())?;
    Ok(Duration::from_secs(seconds))
}

pub fn parse_go_duration(value: &str) -> Result<Duration, String> {
    let text = value.trim();
    if text.is_empty() {
        return Err("expected a duration such as 1s or 1h30m".to_owned());
    }
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    if text.starts_with('-') && !unsigned.is_empty() {
        return Err("duration must not be negative".to_owned());
    }
    if unsigned.is_empty() {
        return Err("expected a duration such as 1s or 1h30m".to_owned());
    }
    if unsigned == "0" {
        return Ok(Duration::ZERO);
    }
    let mut rest = unsigned;
    let mut nanos: u128 = 0;
    while !rest.is_empty() {
        let (int, fraction, tail) =
            split_number(rest).ok_or_else(|| "invalid duration: expected a number".to_owned())?;
        let (unit, tail) = split_unit(tail)
            .ok_or_else(|| "invalid duration: expected a unit (ns, us, ms, s, m, h)".to_owned())?;
        let scale = 10_u128
            .checked_pow(u32::try_from(fraction.len()).map_err(|_| "duration is too large")?)
            .ok_or("duration is too large")?;
        let fract = if fraction.is_empty() {
            0
        } else {
            fraction
                .parse::<u128>()
                .map_err(|_| "invalid duration: bad fraction".to_owned())?
        };
        let part = int
            .checked_mul(unit)
            .and_then(|value| value.checked_add(fract.checked_mul(unit)? / scale))
            .ok_or("duration is too large")?;
        nanos = nanos.checked_add(part).ok_or("duration is too large")?;
        rest = tail;
    }
    let seconds = u64::try_from(nanos / 1_000_000_000).map_err(|_| "duration is too large")?;
    let subsecond = u32::try_from(nanos % 1_000_000_000).expect("nanoseconds fit u32");
    Ok(Duration::new(seconds, subsecond))
}

fn split_number(text: &str) -> Option<(u128, &str, &str)> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    let int_end = index;
    let fraction = if index < bytes.len() && bytes[index] == b'.' {
        index += 1;
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        &text[start..index]
    } else {
        ""
    };
    if int_end == 0 && fraction.is_empty() {
        return None;
    }
    let int = if int_end == 0 {
        0
    } else {
        text[..int_end].parse().ok()?
    };
    Some((int, fraction, &text[index..]))
}

fn split_unit(text: &str) -> Option<(u128, &str)> {
    for (unit, nanos) in [
        ("ns", 1_u128),
        ("us", 1_000),
        ("µs", 1_000),
        ("μs", 1_000),
        ("ms", 1_000_000),
        ("s", 1_000_000_000),
        ("m", 60_000_000_000),
        ("h", 3_600_000_000_000),
    ] {
        if let Some(rest) = text.strip_prefix(unit) {
            return Some((nanos, rest));
        }
    }
    None
}

#[must_use]
pub fn u64_in_range(min: u64, max: u64) -> RangedU64ValueParser<u64> {
    clap::value_parser!(u64).range(min..=max)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "debug" => Self::Debug,
            "warn" => Self::Warn,
            "error" => Self::Error,
            _ => Self::Info,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(vars: &[(&str, &str)], file: std::io::Result<&str>) -> Result<Secret, ConfigError> {
        let file = file.map_err(|error| error.kind());
        secret_from(
            "TOKEN",
            &|key| {
                vars.iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| (*value).to_owned())
            },
            &|path| {
                assert_eq!(path, "/run/token");
                file.map(|text| text.as_bytes().to_vec())
                    .map_err(std::io::Error::from)
            },
        )
    }

    #[test]
    fn a_mounted_file_wins_over_the_variable() {
        let both = [("TOKEN", "from-env"), ("TOKEN_FILE", "/run/token")];
        assert_eq!(
            load(&both, Ok("  from-file\n")).expect("file").expose(),
            "from-file"
        );
        assert_eq!(
            load(&[("TOKEN", " from-env ")], Ok("unused"))
                .expect("env")
                .expose(),
            "from-env"
        );
    }

    #[test]
    fn a_broken_file_never_falls_back_to_the_variable() {
        let both = [("TOKEN", "from-env"), ("TOKEN_FILE", "/run/token")];
        assert!(matches!(
            load(&both, Ok(" \n")),
            Err(ConfigError::EmptySecret { .. })
        ));
        let error = load(&both, Err(std::io::ErrorKind::PermissionDenied.into()))
            .expect_err("unreadable file");
        assert!(matches!(
            error,
            ConfigError::SecretFile {
                kind: std::io::ErrorKind::PermissionDenied,
                ..
            }
        ));
        assert!(!error.to_string().contains("from-env"));
    }

    #[test]
    fn blank_variables_count_as_unset() {
        assert_eq!(
            load(&[("TOKEN", "from-env"), ("TOKEN_FILE", " ")], Ok("unused"))
                .expect("env")
                .expose(),
            "from-env"
        );
        for vars in [&[][..], &[("TOKEN", " ")][..]] {
            assert!(matches!(
                load(vars, Ok("unused")),
                Err(ConfigError::Missing { .. })
            ));
        }
    }

    #[test]
    fn the_process_environment_and_disk_are_the_default_source() {
        let name = format!("HOME_CONFIG_TEST_{}", std::process::id());
        let path = std::env::temp_dir().join(format!("{name}.secret"));
        std::fs::write(&path, "from-disk\n").expect("write");
        // SAFETY: the name is unique to this test, so no other test reads it.
        unsafe { std::env::set_var(format!("{name}_FILE"), &path) };
        let secret = secret_from_env(&name);
        unsafe { std::env::remove_var(format!("{name}_FILE")) };
        let _ = std::fs::remove_file(path);
        assert_eq!(secret.expect("secret").expose(), "from-disk");
    }

    #[test]
    fn value_parsers_are_bounded() {
        assert_eq!(
            parse_listen("127.0.0.1:8099").expect("listen"),
            "127.0.0.1:8099".parse().expect("addr")
        );
        assert!(parse_listen("nope").is_err());
        assert_eq!(
            parse_duration_seconds("180").expect("duration"),
            Duration::from_secs(180)
        );
        assert!(parse_duration_seconds("-1").is_err());
        assert!(parse_duration_seconds("1.5").is_err());
    }

    #[test]
    fn go_durations_match_time_parse_duration() {
        for (text, nanos) in [
            ("0", 0_u64),
            ("1ns", 1),
            ("250ms", 250_000_000),
            ("1s", 1_000_000_000),
            ("5m", 300_000_000_000),
            ("1h30m", 5_400_000_000_000),
            ("1.5s", 1_500_000_000),
            ("2h45m10.5s", 9_910_500_000_000),
            ("1us", 1_000),
            ("1µs", 1_000),
            ("1μs", 1_000),
            ("+30s", 30_000_000_000),
            ("+0", 0),
        ] {
            assert_eq!(
                parse_go_duration(text).expect(text),
                Duration::from_nanos(nanos),
                "{text}"
            );
        }
        for text in [
            "", "+", "-", "1", "-1s", "1x", "1.2.3s", "1sfoo", "ms", ".s",
        ] {
            assert!(parse_go_duration(text).is_err(), "{text:?} must fail");
        }
    }

    #[test]
    fn log_level_is_case_insensitive_with_info_default() {
        assert_eq!(LogLevel::parse("DEBUG"), LogLevel::Debug);
        assert_eq!(LogLevel::parse("warn"), LogLevel::Warn);
        assert_eq!(LogLevel::parse("nonsense"), LogLevel::Info);
    }
}
