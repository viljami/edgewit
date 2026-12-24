//! `WEEK` and `YEARWEEK`: the week of a year in the eight modes the plugin counts weeks in.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/functions/>

use jiff::civil::{Date, Weekday};

use super::eval::Bad;

/// How a mode counts: whether weeks start on Monday, and the fewest days of a year its first week has.
fn mode(mode: i64) -> Result<(bool, i64), Bad> {
    Ok(match mode {
        0 | 2 => (false, 7),
        1 | 3 => (true, 5),
        4 | 6 => (false, 4),
        5 | 7 => (true, 7),
        _ => {
            return Err(Bad {
                kind: "SemanticCheckException",
                message: format!("mode:{mode} is invalid, please use mode value between 0-7"),
            });
        }
    })
}

/// The number of the week `date` is in, by itself: the days after the first week's start, in sevens. The days before
/// the first week belong to the last week of the year before, and the last days to the next year's first week when it
/// has them.
fn number(date: Date, monday: bool, least: i64) -> i64 {
    let of_year = |year: i16, day: i64| {
        let first = Date::constant(year, 1, 1).weekday();
        // How many days into a week the year starts.
        let into = i64::from(if monday {
            first.to_monday_zero_offset()
        } else {
            first.to_sunday_zero_offset()
        });
        // The days of January before the first full week that counts.
        let start = if 7 - into >= least { -into } else { 7 - into };
        (day - 1 - start).div_euclid(7) + 1
    };
    let day = i64::from(date.day_of_year());
    let week = of_year(date.year(), day);
    if week < 1 {
        let year = date.year() - 1;
        return of_year(
            year,
            day + i64::from(Date::constant(year, 1, 1).days_in_year()),
        );
    }
    let days = i64::from(date.days_in_year());
    if of_year(date.year() + 1, day - days) >= 1 {
        return 1;
    }
    week
}

/// The week of `date` in `mode`: 0 in the modes that count the days before a year's first week as its own.
pub fn week(date: Date, at: i64) -> Result<i64, Bad> {
    let (monday, least) = mode(at)?;
    let number = number(date, monday, least);
    let early = number > 51 && date.day() < 7 && matches!(at, 0 | 1 | 4 | 5);
    Ok(if early { 0 } else { number })
}

/// The year of the week `date` is in, in `mode`. The last days of a year that are in the first week of the next keep
/// their own year, as the plugin has it.
pub fn year(date: Date, at: i64) -> Result<i64, Bad> {
    let week = week(date, at)?;
    let year = i64::from(date.year());
    Ok(if week > 51 && date.day() < 7 {
        year - 1
    } else {
        year
    })
}

/// `YEARWEEK`: the year and the week as one number. A day before the first week counts in the mode 2, or 7 for the
/// modes from 5 on, where it is in the last week of the year before.
pub fn year_week(date: Date, at: i64) -> Result<i64, Bad> {
    let at = match week(date, at)? {
        0 if at <= 4 => 2,
        0 => 7,
        _ => at,
    };
    Ok(year(date, at)? * 100 + week(date, at)?)
}

/// The day of the week from 1, Sunday first.
pub fn day_of_week(date: Date) -> i64 {
    i64::from(date.weekday().to_sunday_one_offset())
}

/// The English name of `date`'s weekday.
pub fn day_name(date: Date) -> &'static str {
    match date.weekday() {
        Weekday::Monday => "Monday",
        Weekday::Tuesday => "Tuesday",
        Weekday::Wednesday => "Wednesday",
        Weekday::Thursday => "Thursday",
        Weekday::Friday => "Friday",
        Weekday::Saturday => "Saturday",
        Weekday::Sunday => "Sunday",
    }
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The English name of `date`'s month.
pub fn month_name(date: Date) -> &'static str {
    MONTHS[usize::from(date.month().unsigned_abs()) - 1]
}

/// The month whose name, or its first three letters with `short`, `text` starts with, and how long that is.
pub fn month_named(text: &str, short: bool) -> Option<(i8, usize)> {
    (1..).zip(MONTHS).find_map(|(number, name)| {
        let name = if short { &name[..3] } else { name };
        let head = text.get(..name.len())?;
        head.eq_ignore_ascii_case(name)
            .then_some((number, name.len()))
    })
}

#[cfg(test)]
mod tests;
