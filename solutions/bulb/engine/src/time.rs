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
        Self::at(Timestamp::now(), &zone())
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
pub fn zone() -> TimeZone {
    TimeZone::try_system().unwrap_or_else(|_| os_offset_zone())
}

fn os_offset_zone() -> TimeZone {
    jiff::tz::Offset::from_seconds(os_utc_offset_seconds()).map_or(TimeZone::UTC, TimeZone::fixed)
}

#[cfg(windows)]
fn os_utc_offset_seconds() -> i32 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;
    let mut info = TIME_ZONE_INFORMATION::default();
    let id = unsafe { GetTimeZoneInformation(&raw mut info) };
    let extra = if id == TIME_ZONE_ID_DAYLIGHT {
        info.DaylightBias
    } else {
        info.StandardBias
    };
    -(info.Bias + extra) * 60
}

#[cfg(not(windows))]
const fn os_utc_offset_seconds() -> i32 {
    0
}

#[must_use]
pub fn local_hms(stamp: Timestamp) -> String {
    Local::at(stamp, &zone()).hms()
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

    #[test]
    fn fixed_offset_shifts_clock_and_date() {
        let t: Timestamp = "2026-12-18T23:44:00Z".parse().unwrap();
        let plus5 = TimeZone::fixed(jiff::tz::offset(5));
        let l = Local::at(t, &plus5);
        assert_eq!(l.hm(), "04:44");
        assert_eq!(l.long_date(), "суббота, 19 декабря");
        assert_eq!(Local::at(t, &TimeZone::UTC).hm(), "23:44");
    }
}
