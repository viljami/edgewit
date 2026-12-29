//! Reading dates and times: from values of each type, from text as the plugin reads it, and from numbers written as
//! dates (`20240131`).

use jiff::{
    civil::{Date, DateTime, Time},
    tz::{Offset, TimeZone},
};

use super::{
    eval::{Bad, Context},
    value::Val,
};

/// The days from the year 0 to 1970.
pub const DAYS_TO_EPOCH: i64 = 719_528;

const EPOCH: Date = Date::constant(1970, 1, 1);

impl Context {
    /// The date of `value`, a time being today's.
    ///
    /// # Errors
    ///
    /// Text that writes no date.
    pub fn date(&self, value: &Val) -> Result<Date, Bad> {
        match value {
            Val::Date(date) => Ok(*date),
            Val::Stamp(stamp) => Ok(stamp.date()),
            Val::Time(_) => Ok(self.now.date()),
            other => date(&other.text()),
        }
    }

    /// The time of day of `value`, midnight of a date.
    ///
    /// # Errors
    ///
    /// Text that writes no time.
    pub fn time(value: &Val) -> Result<Time, Bad> {
        match value {
            Val::Date(_) => Ok(Time::midnight()),
            Val::Stamp(stamp) => Ok(stamp.time()),
            Val::Time(time) => Ok(*time),
            other => time(&other.text()),
        }
    }

    /// The date and time of `value`: of a date at midnight, of a time today.
    ///
    /// # Errors
    ///
    /// Text that writes no date and time.
    pub fn stamp(&self, value: &Val) -> Result<DateTime, Bad> {
        match value {
            Val::Date(date) => Ok(date.to_datetime(Time::midnight())),
            Val::Stamp(stamp) => Ok(*stamp),
            Val::Time(time) => Ok(self.now.date().to_datetime(*time)),
            other => stamp(&other.text()),
        }
    }
}

/// The date `text` writes: `yyyy-MM-dd`, with or without a time after a space.
pub fn date(text: &str) -> Result<Date, Bad> {
    plain(text).map(DateTime::date).ok_or_else(|| {
        Bad::evaluation(format!(
            "date:{text} in unsupported format, please use 'yyyy-MM-dd'"
        ))
    })
}

/// The time `text` writes: `HH:mm[:ss[.f]]`, alone or after a date.
pub fn time(text: &str) -> Result<Time, Bad> {
    clock(text)
        .or_else(|| {
            text.contains(' ')
                .then(|| plain(text))
                .flatten()
                .map(DateTime::time)
        })
        .ok_or_else(|| {
            Bad::evaluation(format!(
                "time:{text} in unsupported format, please use 'HH:mm:ss[.SSSSSSSSS]'"
            ))
        })
}

/// The date and time `text` writes: `yyyy-MM-dd[ HH:mm[:ss[.f]]]`, or as ISO 8601 with a `T` and a zone.
pub fn stamp(text: &str) -> Result<DateTime, Bad> {
    plain(text)
        .or_else(|| {
            let iso = text.contains('T').then_some(text)?;
            let zoned: Option<jiff::Timestamp> = iso.parse().ok();
            zoned
                .map(|at| TimeZone::UTC.to_datetime(at))
                .or_else(|| iso.parse().ok())
        })
        .ok_or_else(|| {
            Bad::evaluation(format!(
                "timestamp:{text} in unsupported format, please use 'yyyy-MM-dd HH:mm:ss[.SSSSSSSSS]' or ISO 8601 \
                 format"
            ))
        })
}

/// The milliseconds since 1970 at the date and time that `text` writes, in UTC.
pub fn millis(text: &str) -> Option<i64> {
    let stamp = TimeZone::UTC.to_timestamp(stamp(text).ok()?).ok()?;
    Some(stamp.as_millisecond())
}

/// `yyyy-MM-dd[ HH:mm[:ss[.f]]]`.
fn plain(text: &str) -> Option<DateTime> {
    let (date, time) = match text.split_once(' ') {
        Some((date, time)) => (date, clock(time)?),
        None => (text, Time::midnight()),
    };
    let digits = |at: usize| date.as_bytes().get(at).is_some_and(u8::is_ascii_digit);
    (date.len() == 10 && digits(0) && digits(9)).then_some(())?;
    Some(date.parse::<Date>().ok()?.to_datetime(time))
}

/// `HH:mm[:ss[.f]]`.
fn clock(text: &str) -> Option<Time> {
    let two = |part: &str| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_digit());
    let mut parts = text.splitn(3, ':');
    let (hour, minute) = (parts.next()?, parts.next()?);
    let second = parts.next().unwrap_or("00");
    let whole = second.split('.').next()?;
    (two(hour) && two(minute) && two(whole)).then_some(())?;
    // A leap second is no time here, as the plugin reads none.
    (whole != "60").then_some(())?;
    format!("{hour}:{minute}:{second}").parse().ok()
}

/// The date and time the digits of `number` write: `[yy]yyMMdd` or `[yy]yyMMddHHmmss`, a year of two digits being
/// one from 1970 to 2069.
pub fn numbered(number: i64) -> Option<DateTime> {
    let (date, clock) = if number >= 1_000_000_000 {
        (number / 1_000_000, number % 1_000_000)
    } else {
        (number, 0)
    };
    (date > 100).then_some(())?;
    let year = match date / 10_000 {
        year @ 0..=69 => year + 2000,
        year @ 70..=99 => year + 1900,
        year => year,
    };
    let part = |number: i64| i8::try_from(number % 100).ok();
    let date = Date::new(i16::try_from(year).ok()?, part(date / 100)?, part(date)?).ok()?;
    let time = Time::new(part(clock / 10_000)?, part(clock / 100)?, part(clock)?, 0).ok()?;
    Some(date.to_datetime(time))
}

/// The day `date` is, counted from the year 0.
pub fn day_number(date: Date) -> i64 {
    EPOCH.duration_until(date).as_hours() / 24 + DAYS_TO_EPOCH
}

/// The date of the day `number`, counted from the year 0.
pub fn day_numbered(number: i64) -> Option<Date> {
    let days = number.checked_sub(DAYS_TO_EPOCH)?;
    EPOCH
        .checked_add(jiff::Span::new().try_days(days).ok()?)
        .ok()
}

/// The seconds from 1970 to `stamp`, with their fraction.
pub fn epoch_seconds(stamp: DateTime) -> f64 {
    EPOCH
        .to_datetime(Time::midnight())
        .duration_until(stamp)
        .as_secs_f64()
}

/// The microseconds from 1970 to `stamp`.
pub fn micros(stamp: DateTime) -> i64 {
    let since = EPOCH.to_datetime(Time::midnight()).duration_until(stamp);
    i64::try_from(since.as_micros()).unwrap_or(i64::MAX)
}

/// The date and time `micros` microseconds from 1970.
pub fn of_micros(micros: i64) -> Option<DateTime> {
    EPOCH
        .to_datetime(Time::midnight())
        .checked_add(jiff::SignedDuration::from_micros(micros))
        .ok()
}

/// The zone `name` names: `UTC`, `Z`, `Europe/Helsinki` or an offset from `-13:59` to `+14:00`.
pub fn zone(name: &str) -> Option<TimeZone> {
    if name == "Z" {
        return Some(TimeZone::UTC);
    }
    let Some(sign) = name
        .chars()
        .next()
        .filter(|first| matches!(first, '+' | '-'))
    else {
        return TimeZone::get(name).ok();
    };
    let (hours, minutes) = name[1..].split_once(':')?;
    (hours.len() == 2 && minutes.len() == 2).then_some(())?;
    let minutes =
        hours.parse::<i32>().ok()? * 60 + minutes.parse::<i32>().ok().filter(|part| *part < 60)?;
    let minutes = if sign == '-' { -minutes } else { minutes };
    (-839..=840).contains(&minutes).then_some(())?;
    Some(TimeZone::fixed(Offset::from_seconds(minutes * 60).ok()?))
}

#[cfg(test)]
mod tests;
