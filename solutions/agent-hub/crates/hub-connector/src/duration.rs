use hub_protocol::contract::MAX_GRANT_SECONDS;

const MINUTE: u32 = 60;
const HOUR: u32 = 60 * MINUTE;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a duration is a number of minutes or hours, such as 15m or 4h, up to 720h")]
pub struct DurationError;

pub fn parse_seconds(text: &str) -> Result<u32, DurationError> {
    let (number, unit) = match text.strip_suffix('h') {
        Some(number) => (number, HOUR),
        None => (text.strip_suffix('m').ok_or(DurationError)?, MINUTE),
    };
    if !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(DurationError);
    }
    number
        .parse::<u32>()
        .ok()
        .and_then(|number| number.checked_mul(unit))
        .filter(|seconds| (1..=MAX_GRANT_SECONDS).contains(seconds))
        .ok_or(DurationError)
}

#[must_use]
pub fn show_seconds(seconds: u32) -> String {
    let (hours, minutes, rest) = (seconds / HOUR, seconds % HOUR / MINUTE, seconds % MINUTE);
    let parts = [(hours, "h"), (minutes, "min"), (rest, "s")];
    let shown: Vec<String> = parts
        .into_iter()
        .filter(|(value, _)| *value > 0)
        .map(|(value, unit)| format!("{value} {unit}"))
        .collect();
    if shown.is_empty() {
        "0 s".to_owned()
    } else {
        shown.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_minutes_or_hours_within_the_limit_of_the_format() {
        assert_eq!(parse_seconds("15m"), Ok(900));
        assert_eq!(parse_seconds("4h"), Ok(14_400));
        assert_eq!(parse_seconds("720h"), Ok(MAX_GRANT_SECONDS));
        for text in [
            "",
            "h",
            "0m",
            "1",
            "1d",
            "-1h",
            "+1h",
            "721h",
            "1.5h",
            "99999999h",
        ] {
            assert_eq!(parse_seconds(text), Err(DurationError), "{text}");
        }
    }

    #[test]
    fn every_second_is_shown() {
        assert_eq!(show_seconds(3600), "1 h");
        assert_eq!(show_seconds(5461), "1 h 31 min 1 s");
        assert_eq!(show_seconds(0), "0 s");
    }
}
