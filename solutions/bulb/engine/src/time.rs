use jiff::{Timestamp, Zoned, civil::Date, tz::TimeZone};

const WEEKDAYS: [&str; 7] = [
    "понедельник",
    "вторник",
    "среда",
    "четверг",
    "пятница",
    "суббота",
    "воскресенье",
];
const WEEKDAYS_SHORT: [&str; 7] = ["пн", "вт", "ср", "чт", "пт", "сб", "вс"];
const MONTHS: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local {
    pub year: i16,
    pub month: i8,
    pub day: i8,
    pub weekday: u8,
    pub hour: i8,
    pub minute: i8,
    pub second: i8,
}

impl Local {
    #[must_use]
    pub fn at(stamp: Timestamp, zone: &TimeZone) -> Self {
        let z = stamp.to_zoned(zone.clone());
        Self::from_zoned(&z)
    }

    #[must_use]
    pub fn now() -> Self {
        Self::from_zoned(&Zoned::now())
    }

    fn from_zoned(z: &Zoned) -> Self {
        Self {
            year: z.year(),
            month: z.month(),
            day: z.day(),
            weekday: z.weekday().to_monday_zero_offset() as u8,
            hour: z.hour(),
            minute: z.minute(),
            second: z.second(),
        }
    }

    #[must_use]
    pub fn hm(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    #[must_use]
    pub fn hms(&self) -> String {
        format!("{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
    }

    #[must_use]
    pub fn long_date(&self) -> String {
        format!(
            "{}, {} {}",
            WEEKDAYS[usize::from(self.weekday) % 7],
            self.day,
            MONTHS[(self.month.clamp(1, 12) - 1) as usize]
        )
    }
}

#[must_use]
pub fn weekday_short(iso: &str) -> String {
    iso.parse::<Date>().map_or_else(
        |_| "--".to_owned(),
        |d| WEEKDAYS_SHORT[d.weekday().to_monday_zero_offset() as usize].to_owned(),
    )
}

#[must_use]
pub fn local_hms(stamp: Timestamp) -> String {
    Local::at(stamp, &TimeZone::system()).hms()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn russian_long_date_and_short_weekday() {
        let t: Timestamp = "2026-12-18T09:05:07Z".parse().unwrap();
        let l = Local::at(t, &TimeZone::UTC);
        assert_eq!(l.long_date(), "пятница, 18 декабря");
        assert_eq!(l.hm(), "09:05");
        assert_eq!(l.hms(), "09:05:07");
        assert_eq!(weekday_short("2026-12-20"), "вс");
        assert_eq!(weekday_short("bad"), "--");
    }
}
