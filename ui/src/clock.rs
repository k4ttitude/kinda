//! The calendar between the RTC, the "Date and time" screen and
//! `Timestamp`, the seconds since 2000 the rest of Kinda counts in. All of
//! it is local time: Kinda has no time zones.

use core::ops::RangeInclusive;

use crate::stats::Timestamp;

pub mod pcf8563;
#[cfg(test)]
mod tests;

/// The years Kinda's clock covers: the RTC keeps two digits, and a
/// `Timestamp` starts in 2000.
pub const YEARS: RangeInclusive<u16> = 2000..=2099;

/// A date and a time of day, 24-hour. The fields are private to `clock`, so
/// one built with `new` or stepped is always a real date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
}

/// What the "Date and time" screen steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Year,
    Month,
    Day,
    Hour,
    Minute,
}

impl Field {
    pub const ALL: [Self; 5] = [Self::Year, Self::Month, Self::Day, Self::Hour, Self::Minute];
}

impl DateTime {
    /// Where the "Date and time" screen starts while the clock is unset:
    /// noon on the day the screen was written, so a user has few steps to go.
    pub const START: Self = Self { year: 2026, month: 12, day: 22, hour: 12, minute: 0, second: 0 };

    /// `None` if there's no such date or time, or the year isn't in `YEARS`.
    #[must_use]
    pub fn new(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Option<Self> {
        let real = YEARS.contains(&year)
            && (1..=12).contains(&month)
            && (1..=days_in_month(year, month)).contains(&day)
            && hour < 24
            && minute < 60
            && second < 60;
        real.then_some(Self { year, month, day, hour, minute, second })
    }

    /// `None` after 2099.
    #[must_use]
    pub fn from_timestamp(at: Timestamp) -> Option<Self> {
        let (year, month, day) = civil(at.day());
        let seconds = at.0 % Timestamp::DAY;
        Self::new(
            u16::try_from(year).ok()?,
            month,
            day,
            u8::try_from(seconds / Timestamp::HOUR).ok()?,
            u8::try_from(seconds % Timestamp::HOUR / Timestamp::MINUTE).ok()?,
            u8::try_from(seconds % Timestamp::MINUTE).ok()?,
        )
    }

    #[must_use]
    pub fn timestamp(self) -> Timestamp {
        let time = u64::from(self.hour) * Timestamp::HOUR + u64::from(self.minute) * Timestamp::MINUTE + u64::from(self.second);
        Timestamp(self.days() * Timestamp::DAY + time)
    }

    /// Days since 2000-01-01.
    fn days(self) -> u64 {
        // The years are 2000 to 2099, where every fourth is a leap year.
        let years = u64::from(self.year.saturating_sub(*YEARS.start()));
        let months: u64 = (1..self.month).map(|month| u64::from(days_in_month(self.year, month))).sum();
        years * 365 + years.div_ceil(4) + months + u64::from(self.day) - 1
    }

    /// Days since Sunday, 0 to 6. 2000-01-01 was a Saturday.
    #[must_use]
    pub fn weekday(self) -> u8 {
        // A remainder of 7 fits.
        ((self.days() + 6) % 7) as u8
    }

    /// `field`'s value, as the screen shows it.
    #[must_use]
    pub fn get(self, field: Field) -> u16 {
        match field {
            Field::Year => self.year,
            Field::Month => self.month.into(),
            Field::Day => self.day.into(),
            Field::Hour => self.hour.into(),
            Field::Minute => self.minute.into(),
        }
    }

    /// `field` moved by `delta`. It wraps within its own range and leaves
    /// the others alone, but for a day the new month doesn't have: that
    /// becomes the month's last.
    #[must_use]
    pub fn step(self, field: Field, delta: i8) -> Self {
        let mut new = self;
        match field {
            Field::Year => {
                let past = wrap(self.year.saturating_sub(*YEARS.start()), delta, *YEARS.end() - *YEARS.start() + 1);
                new.year = YEARS.start() + past;
            }
            // The wrapped values below are under 60: they fit a u8.
            Field::Month => new.month = wrap(u16::from(self.month) - 1, delta, 12) as u8 + 1,
            Field::Day => new.day = wrap(u16::from(self.day) - 1, delta, days_in_month(self.year, self.month).into()) as u8 + 1,
            Field::Hour => new.hour = wrap(self.hour.into(), delta, 24) as u8,
            Field::Minute => new.minute = wrap(self.minute.into(), delta, 60) as u8,
        }
        new.day = new.day.min(days_in_month(new.year, new.month));
        new
    }

    /// The same minute at 0 seconds, as "Set" writes it.
    #[must_use]
    pub const fn at_the_minute(self) -> Self {
        Self { second: 0, ..self }
    }
}

/// `value + delta` in `0..range`, wrapping around either end.
fn wrap(value: u16, delta: i8, range: u16) -> u16 {
    let sum = i32::from(value) + i32::from(delta);
    // In 0..range, which is a u16.
    sum.rem_euclid(i32::from(range)) as u16
}

/// The days of `month` (1 to 12) in a year of `YEARS`.
const fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        // 2000 is a leap year too, so four is enough in `YEARS`.
        2 if year.is_multiple_of(4) => 29,
        2 => 28,
        _ => 31,
    }
}

/// The date of day `days` since 2000-01-01: (year, month 1–12, day 1–31).
/// Howard Hinnant's `civil_from_days`, counted from 1600-03-01 (one 400-year
/// era before 2000-03-01, day 60), so every step stays positive and a leap
/// day comes last in its year.
pub(crate) fn civil(days: u64) -> (u64, u8, u8) {
    const ERA: u64 = 146_097;
    let z = days + ERA - 60;
    let (era, doe) = (z / ERA, z % ERA);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / (ERA - 1)) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    // Fits: 1..=31 and 1..=12.
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u8;
    (1600 + era * 400 + yoe + u64::from(m <= 2), m, d)
}
