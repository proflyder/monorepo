use serde::Deserialize;
use serde_json::Value;

const MINUTE_MS: i64 = 60_000;
const SEARCH_MINUTES: i64 = 366 * 24 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span(pub u64);

impl Span {
    #[must_use]
    pub fn millis(self) -> i64 {
        i64::try_from(self.0.saturating_mul(1000)).unwrap_or(i64::MAX)
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        let raw = raw.trim();
        let split = raw.find(|c: char| !c.is_ascii_digit()).unwrap_or(raw.len());
        let (digits, unit) = raw.split_at(split);
        let amount: u64 = digits
            .parse()
            .map_err(|_| format!("{raw:?} is not a duration like 90s, 15m, 2h, 3d or 1w"))?;
        let factor = match unit.trim() {
            "" | "s" => 1,
            "m" => 60,
            "h" => 3600,
            "d" => 86_400,
            "w" => 604_800,
            _ => return Err(format!("{raw:?} has an unknown duration unit")),
        };
        match amount.checked_mul(factor) {
            Some(0) | None => Err(format!("{raw:?} must be a positive duration")),
            Some(seconds) => Ok(Self(seconds)),
        }
    }
}

impl<'de> Deserialize<'de> for Span {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Value::deserialize(deserializer)? {
            Value::Number(number) => match number.as_u64() {
                Some(seconds) if seconds > 0 => Ok(Self(seconds)),
                _ => Err(serde::de::Error::custom(
                    "a duration in seconds must be positive",
                )),
            },
            Value::String(text) => Self::parse(&text).map_err(serde::de::Error::custom),
            _ => Err(serde::de::Error::custom(
                "a duration is a number of seconds or a string like 15m",
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Schedule {
    Every(Span),
    Cron(Cron),
}

impl Schedule {
    pub fn parse(raw: &str) -> Result<Self, String> {
        if raw.split_whitespace().count() == 5 {
            return Cron::parse(raw).map(Self::Cron);
        }
        Span::parse(raw).map(Self::Every)
    }

    #[must_use]
    pub fn next(&self, last_run: Option<i64>, now: i64, zone: &jiff::tz::TimeZone) -> i64 {
        match (self, last_run) {
            (Self::Every(_), None) => now,
            (Self::Cron(cron), None) => cron.next_after(now, zone).unwrap_or(i64::MAX),
            (Self::Every(span), Some(last)) => last.saturating_add(span.millis()),
            (Self::Cron(cron), Some(last)) => cron.next_after(last, zone).unwrap_or(i64::MAX),
        }
    }
}

impl<'de> Deserialize<'de> for Schedule {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let parsed = match Value::deserialize(deserializer)? {
            Value::Number(number) => number
                .as_u64()
                .filter(|seconds| *seconds > 0)
                .map(|seconds| Self::Every(Span(seconds)))
                .ok_or_else(|| "an interval in seconds must be positive".to_owned()),
            Value::String(text) => Self::parse(&text),
            Value::Object(fields) => match (fields.get("interval"), fields.get("cron")) {
                (Some(interval), None) => serde_json::from_value::<Span>(interval.clone())
                    .map(Self::Every)
                    .map_err(|error| error.to_string()),
                (None, Some(Value::String(cron))) => Cron::parse(cron).map(Self::Cron),
                _ => Err("schedule needs exactly one of interval or cron".to_owned()),
            },
            _ => Err("schedule is an interval like 15m or a five-field cron line".to_owned()),
        };
        parsed.map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cron {
    minutes: Vec<bool>,
    hours: Vec<bool>,
    days: Vec<bool>,
    months: Vec<bool>,
    weekdays: Vec<bool>,
    any_day: bool,
    any_weekday: bool,
}

impl Cron {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let fields: Vec<&str> = raw.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = fields.as_slice() else {
            return Err(format!("cron {raw:?} must have five fields"));
        };
        let mut weekdays =
            field(weekday, 0, 7).map_err(|error| format!("cron {raw:?}: {error}"))?;
        if weekdays[7] {
            weekdays[0] = true;
        }
        weekdays.truncate(7);
        let parse = |text: &str, low, high| {
            field(text, low, high).map_err(|error| format!("cron {raw:?}: {error}"))
        };
        Ok(Self {
            minutes: parse(minute, 0, 59)?,
            hours: parse(hour, 0, 23)?,
            days: parse(day, 1, 31)?,
            months: parse(month, 1, 12)?,
            weekdays,
            any_day: *day == "*",
            any_weekday: *weekday == "*",
        })
    }

    fn matches(&self, time: &jiff::Zoned) -> bool {
        let at = |set: &[bool], value: i8| {
            usize::try_from(value)
                .ok()
                .and_then(|index| set.get(index).copied())
                .unwrap_or(false)
        };
        let day = at(&self.days, time.day());
        let weekday = at(&self.weekdays, time.weekday().to_sunday_zero_offset());
        let day_matches = match (self.any_day, self.any_weekday) {
            (false, false) => day || weekday,
            _ => day && weekday,
        };
        at(&self.minutes, time.minute())
            && at(&self.hours, time.hour())
            && at(&self.months, time.month())
            && day_matches
    }

    #[must_use]
    pub fn next_after(&self, after: i64, zone: &jiff::tz::TimeZone) -> Option<i64> {
        let first = after.div_euclid(MINUTE_MS).checked_add(1)?;
        (first..first.checked_add(SEARCH_MINUTES)?)
            .map(|minute| minute * MINUTE_MS)
            .find(|millis| {
                jiff::Timestamp::from_millisecond(*millis).is_ok_and(|stamp| {
                    let local = stamp.to_zoned(zone.clone());
                    self.matches(&local) && first_occurrence(&local, stamp, zone)
                })
            })
    }
}

fn first_occurrence(
    local: &jiff::Zoned,
    stamp: jiff::Timestamp,
    zone: &jiff::tz::TimeZone,
) -> bool {
    zone.to_ambiguous_timestamp(local.datetime())
        .earlier()
        .is_ok_and(|earliest| earliest == stamp)
}

fn field(text: &str, low: usize, high: usize) -> Result<Vec<bool>, String> {
    let mut set = vec![false; high + 1];
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (
                range,
                step.parse::<usize>()
                    .ok()
                    .filter(|step| *step > 0)
                    .ok_or_else(|| format!("bad step in {part:?}"))?,
            ),
            None => (part, 1),
        };
        let number = |raw: &str| {
            raw.parse::<usize>()
                .ok()
                .filter(|value| (low..=high).contains(value))
                .ok_or_else(|| format!("{raw:?} is outside {low}-{high}"))
        };
        let (start, end) = match range {
            "*" => (low, high),
            _ => match range.split_once('-') {
                Some((start, end)) => (number(start)?, number(end)?),
                None if part.contains('/') => (number(range)?, high),
                None => {
                    let value = number(range)?;
                    (value, value)
                }
            },
        };
        if start > end {
            return Err(format!("range {range:?} is reversed"));
        }
        (start..=end)
            .step_by(step)
            .for_each(|value| set[value] = true);
    }
    Ok(set)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> i64 {
        text.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    #[test]
    fn durations_and_intervals_parse() {
        assert_eq!(Span::parse("90s"), Ok(Span(90)));
        assert_eq!(Span::parse("15m"), Ok(Span(900)));
        assert_eq!(Span::parse("2h"), Ok(Span(7200)));
        assert_eq!(Span::parse("3d"), Ok(Span(259_200)));
        assert!(Span::parse("0m").is_err());
        assert!(Span::parse("5y").is_err());
        assert_eq!(Schedule::parse("30m"), Ok(Schedule::Every(Span(1800))));
        assert!(Schedule::parse("61 * * * *").is_err());
    }

    #[test]
    fn interval_runs_after_the_last_run() {
        let zone = jiff::tz::TimeZone::UTC;
        let every = Schedule::Every(Span(600));
        assert_eq!(every.next(None, 5, &zone), 5);
        assert_eq!(every.next(Some(1_000), 5, &zone), 601_000);
    }

    #[test]
    fn cron_finds_the_next_matching_minute_in_the_zone() {
        let utc = jiff::tz::TimeZone::UTC;
        let weekdays = Cron::parse("0 9 * * 1-5").unwrap();
        let friday_evening = at("2026-11-27T18:00:00Z");
        assert_eq!(
            weekdays.next_after(friday_evening, &utc),
            Some(at("2026-11-30T09:00:00Z"))
        );
        let quarter = Cron::parse("*/15 * * * *").unwrap();
        assert_eq!(
            quarter.next_after(at("2026-11-30T10:07:30Z"), &utc),
            Some(at("2026-11-30T10:15:00Z"))
        );
        let zone = jiff::tz::TimeZone::get("Asia/Almaty").unwrap();
        let morning = Cron::parse("30 8 * * *").unwrap();
        assert_eq!(
            morning.next_after(at("2026-11-30T00:00:00Z"), &zone),
            Some(at("2026-11-30T03:30:00Z"))
        );
        let sunday = Cron::parse("0 0 * * 7").unwrap();
        assert_eq!(
            sunday.next_after(friday_evening, &utc),
            Some(at("2026-11-29T00:00:00Z"))
        );
    }

    #[test]
    fn cron_skips_the_missing_dst_hour() {
        let berlin = jiff::tz::TimeZone::get("Europe/Berlin").unwrap();
        let night = Cron::parse("30 2 * * *").unwrap();
        assert_eq!(
            night.next_after(at("2026-03-28T12:00:00Z"), &berlin),
            Some(at("2026-03-30T00:30:00Z"))
        );
        let evening = Cron::parse("0 20 * * *").unwrap();
        assert_eq!(
            evening.next_after(at("2026-03-29T12:00:00Z"), &berlin),
            Some(at("2026-03-29T18:00:00Z"))
        );
    }

    #[test]
    fn cron_runs_once_in_the_repeated_dst_hour() {
        let berlin = jiff::tz::TimeZone::get("Europe/Berlin").unwrap();
        let night = Cron::parse("30 2 * * *").unwrap();
        let first = night
            .next_after(at("2026-10-24T12:00:00Z"), &berlin)
            .unwrap();
        assert_eq!(first, at("2026-10-25T00:30:00Z"));
        let second = night.next_after(first, &berlin).unwrap();
        assert_eq!(second, at("2026-10-26T01:30:00Z"));
    }

    #[test]
    fn missed_cron_runs_once_after_restart() {
        let utc = jiff::tz::TimeZone::UTC;
        let daily = Schedule::parse("0 20 * * *").unwrap();
        let last = at("2026-11-27T20:00:00Z");
        let now = at("2026-11-30T09:00:00Z");
        let due = daily.next(Some(last), now, &utc);
        assert!(due <= now);
        assert_eq!(daily.next(Some(now), now, &utc), at("2026-11-30T20:00:00Z"));
    }
}
