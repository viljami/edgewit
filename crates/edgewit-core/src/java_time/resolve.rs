//! The date that the fields read from a text give, as Java's `Parsed` puts them together and OpenSearch's
//! `DateFormatters.from` fills what is missing.

use super::{Parsed, Style, fields::Fields, locale::Week, read::Read};
use crate::{
    aggs::zone::Zone,
    date_format::{Fill, civil_from_days, days_from_civil, month_length},
};

const MILLIS_PER_DAY: i64 = 86_400_000;
const NANOS_PER_MILLI: i64 = 1_000_000;
const NANOS_PER_SECOND: i64 = 1_000_000_000;

/// Java's last year; its first is as far on the other side.
const LAST_YEAR: i64 = 999_999_999;

/// Day 0 of the Modified Julian Date, 1858-11-17, before 1970-01-01.
pub(super) const JULIAN_EPOCH: i64 = 40_587;

/// An hour, a minute, a second and a nanosecond.
type Time = [i64; 4];

impl Fields {
    /// The date the fields give, `None` when they contradict each other or say too little. A missing year is 1970, a
    /// missing month or day the first. A missing time is midnight, or at [`Fill::End`] the last of the day, hour, minute
    /// or second; OpenSearch is less strict there. `by_day_of_year` tells of a pattern that has the day of the year.
    pub fn resolve(
        mut self,
        style: Style,
        fill: Fill,
        weeks: Week,
        by_day_of_year: bool,
    ) -> Option<Read> {
        let style = match fill {
            Fill::Start | Fill::Ingest { .. } => style,
            Fill::End => {
                self.default_to_end(by_day_of_year);
                Style::Smart
            }
        };
        if let Fill::Ingest { year, has_zone } = fill {
            if has_zone {
                self.offset = None;
            }
            self.be_in(year);
        }
        let mut date = None;
        self.iso_date(style, &mut date)?;
        self.other_dates(style, weeks, &mut date)?;
        self.iso_date(style, &mut date)?;
        let mut time = None;
        self.time(style, &mut time)?;
        if let Some(days) = date {
            self.agree(days, weeks)?;
        }
        let (days, time) = self.fill(date, time, weeks)?;
        let [hour, minute, second, nanos] = time;
        let of_day = ((hour * 60 + minute) * 60 + second) * 1000 + nanos / NANOS_PER_MILLI;
        let local = days.checked_mul(MILLIS_PER_DAY)?.checked_add(of_day)?;
        let zone = self.zone.or(self.offset.map(Zone::Fixed));
        let parsed = match zone {
            Some(zone) => {
                let instant = zone.instant(local, None);
                Parsed::Offset(instant, local - instant)
            }
            None => Parsed::Local(local),
        };
        let nanos = u32::try_from(nanos % NANOS_PER_MILLI).ok()?;
        Some(Read { parsed, nanos })
    }

    /// Gives the fields that a text left out the values of OpenSearch's parser for upper bounds.
    fn default_to_end(&mut self, by_day_of_year: bool) {
        let day: &[(char, i64)] = if by_day_of_year {
            &[('D', 1)]
        } else {
            &[('M', 1), ('d', 1)]
        };
        let time = [('H', 23), ('m', 59), ('s', 59), ('n', 999_999_999)];
        for (field, value) in day.iter().chain(&time) {
            if self.get(*field).is_none() {
                self.put(*field, *value);
            }
        }
    }

    /// Moves a date that names no year, nor a week of a year, to `year`.
    fn be_in(&mut self, year: i64) {
        let of_week = self.get('x').is_some() && self.get('w').is_some();
        if of_week
            || ['u', 'y', 'g']
                .iter()
                .any(|field| self.get(*field).is_some())
        {
            return;
        }
        let month = self.get('M').unwrap_or(1);
        let last = u32::try_from(month).map_or(31, |month| month_length(year, month));
        let day = match self.get('d').unwrap_or(1) {
            day @ 1..=31 => day.min(last.into()),
            day => day,
        };
        self.take_all(['x', 'w', 'e', 'E', 'W', 'F', 'Q', 'G', 'D']);
        self.put('u', year);
        self.put('M', month);
        self.put('d', day);
        (self.zone, self.offset) = (None, None);
    }

    /// The date of a year with a month and a day, a week of the month and a weekday, or a day of the year.
    fn iso_date(&mut self, style: Style, date: &mut Option<i64>) -> Option<()> {
        self.year_of_era(style)?;
        let Some(year) = self.get('u') else {
            return Some(());
        };
        if year.abs() > LAST_YEAR {
            return None;
        }
        let days = if let (Some(month), Some(day)) = (self.get('M'), self.get('d')) {
            self.take_all(['u', 'M', 'd']);
            of_month(year, month, day, style)?
        } else if let (Some(month), Some(week), Some(weekday)) =
            (self.get('M'), self.get('F'), self.get('E'))
        {
            self.take_all(['u', 'M', 'F', 'E']);
            let first = of_month(year, month, 1, style)?;
            let start = first + within(week, 1..=5)? * 7 - 7;
            let days = start + (weekday - 1 - (start + 3)).rem_euclid(7);
            in_month(days, month)?
        } else if let Some(of_year) = self.get('D') {
            self.take_all(['u', 'D']);
            of_the_year(year, of_year)?
        } else {
            return Some(());
        };
        settle(date, days)
    }

    /// Turns a year with an era into one that counts through; without an era it stays, unless Java guesses one.
    fn year_of_era(&mut self, style: Style) -> Option<()> {
        let Some(of_era) = self.take('y') else {
            return Some(());
        };
        if style != Style::Lenient && of_era < 1 {
            return None;
        }
        let year = match (self.take('G'), self.get('u')) {
            (Some(era), _) => {
                if era == 1 {
                    of_era
                } else {
                    1 - of_era
                }
            }
            (None, None) if style == Style::Strict => {
                self.put('y', of_era);
                return Some(());
            }
            (None, year) => {
                if year.is_none_or(|year| year > 0) {
                    of_era
                } else {
                    1 - of_era
                }
            }
        };
        self.agree_on('u', year)
    }

    /// The dates of a day counted from 1858, and of a weekday in a week of a month or of a week's year.
    fn other_dates(&mut self, style: Style, weeks: Week, date: &mut Option<i64>) -> Option<()> {
        if let Some(day) = self.take('e') {
            let day = within(day, 1..=7)?;
            self.agree_on('E', (weeks.starts + day - 1).rem_euclid(7) + 1)?;
        }
        if let Some(day) = self.take('g') {
            settle(
                date,
                day.checked_sub(JULIAN_EPOCH)
                    .filter(|day| day.abs() / 366 <= LAST_YEAR)?,
            )?;
        }
        let Some(weekday) = self.get('E') else {
            return Some(());
        };
        let of_week = (weekday - 1 - weeks.starts).rem_euclid(7);
        if let (Some(year), Some(month), Some(week)) = (self.get('u'), self.get('M'), self.get('W'))
        {
            self.take_all(['u', 'M', 'W', 'E']);
            let first = of_month(year, month, 1, style)?;
            let days = start_of_week(first, weeks)
                + of_week
                + (within(week, 0..=6)? - week_of_month(first, weeks)) * 7;
            return settle(date, in_month(days, month)?);
        }
        if let (None, Some(year), Some(week)) = (self.get('u'), self.get('x'), self.get('w')) {
            self.take_all(['x', 'w', 'E']);
            let first = first_week(year, weeks)?;
            let last = (first_week(year + 1, weeks)? - first) / 7;
            return settle(date, first + within(week, 1..=last)? * 7 - 7 + of_week);
        }
        Some(())
    }

    /// Settles the time of day, unless the fields give none.
    fn time(&mut self, style: Style, time: &mut Option<Time>) -> Option<()> {
        if let Some(hour) = self.take('k') {
            self.agree_on('H', within(hour, 1..=24)? % 24)?;
        }
        if let Some(hour) = self.take('h') {
            self.agree_on('K', within(hour, 1..=12)? % 12)?;
        }
        if let (Some(half), Some(hour)) = (self.get('a'), self.get('K')) {
            self.take_all(['a', 'K']);
            self.agree_on('H', half * 12 + within(hour, 0..=11)?)?;
        }
        if let Some(nanos) = self.take('N') {
            let nanos = within(nanos, 0..=86_400 * NANOS_PER_SECOND - 1)?;
            self.agree_on_seconds(nanos / NANOS_PER_SECOND)?;
            self.agree_on('n', nanos % NANOS_PER_SECOND)?;
        }
        if let Some(millis) = self.take('A') {
            let millis = within(millis, 0..=MILLIS_PER_DAY - 1)?;
            self.agree_on_seconds(millis / 1000)?;
            let nanos = millis % 1000 * NANOS_PER_MILLI;
            // The digits past the millisecond may come from elsewhere.
            let past = self.get('n').map_or(0, |given| given - nanos);
            self.put('n', nanos + within(past, 0..=NANOS_PER_MILLI - 1)?);
        }
        within(self.get('K').unwrap_or(0), 0..=11)?;
        let given = ['H', 'm', 's', 'n'].map(|field| self.get(field));
        if let (Some(half), None, [None, None, None, None]) = (self.get('a'), self.get('K'), given)
            && style != Style::Strict
        {
            // The middle of the half of the day.
            *time = Some([half * 12 + 6, 0, 0, 0]);
            return Some(());
        }
        for (value, last) in given.into_iter().zip([24, 59, 59, NANOS_PER_SECOND - 1]) {
            within(value.unwrap_or(0), 0..=last)?;
        }
        let given = match given {
            // A second without a minute, or a fraction without a second, says nothing.
            [None, ..] | [_, None, Some(_), _] | [_, None, _, Some(_)] | [_, _, None, Some(_)] => {
                return Some(());
            }
            given => given.map(Option::unwrap_or_default),
        };
        let is_last = given == [24, 0, 0, 0] && style != Style::Strict;
        let agrees = self.get('a').is_none_or(|half| half == given[0] / 12)
            && self.get('K').is_none_or(|hour| hour == given[0] % 12);
        *time = Some(given);
        (agrees && given[0] < 24 || is_last).then_some(())
    }

    /// `seconds` of a day as an hour, a minute and a second.
    fn agree_on_seconds(&mut self, seconds: i64) -> Option<()> {
        self.agree_on('H', seconds / 3600)?;
        self.agree_on('m', seconds / 60 % 60)?;
        self.agree_on('s', seconds % 60)
    }

    /// Whether what the date did not need says the same as the date.
    fn agree(&self, days: i64, weeks: Week) -> Option<()> {
        let (year, month, day) = civil_from_days(days);
        let day = i64::from(day);
        let (era, of_era) = if year > 0 { (1, year) } else { (0, 1 - year) };
        let week_year = week_year(days, year, weeks)?;
        let facts = [
            ('G', era),
            ('u', year),
            ('y', of_era),
            ('Q', (i64::from(month) + 2) / 3),
            ('M', month.into()),
            ('d', day),
            ('D', days - days_from_civil(year, 1, 1) + 1),
            ('E', (days + 3).rem_euclid(7) + 1),
            ('F', (day - 1) / 7 + 1),
            ('W', week_of_month(days, weeks)),
            ('x', week_year),
            ('w', (days - first_week(week_year, weeks)?) / 7 + 1),
        ];
        facts
            .into_iter()
            .all(|(field, fact)| self.get(field).is_none_or(|given| given == fact))
            .then_some(())
    }

    /// `date` and `time`, what is missing filled as `DateFormatters.from` does; `None` when nothing tells the day.
    fn fill(&self, date: Option<i64>, time: Option<Time>, weeks: Week) -> Option<(i64, Time)> {
        let year = self.get('u').or(self.get('y'));
        if year.is_some_and(|year| year.abs() > LAST_YEAR) {
            return None;
        }
        let month = self.get('M');
        let first_day = |year, month| of_month(year, month, 1, Style::Strict);
        let date = match (date, year, month, self.get('d'), self.get('D')) {
            (Some(days), ..) => Some(days),
            (None, Some(year), Some(month), Some(day), _) => {
                Some(of_month(year, month, day, Style::Strict)?)
            }
            (None, Some(year), _, _, Some(of_year)) => Some(of_the_year(year, of_year)?),
            _ => None,
        };
        let day = match (date, time, year, month) {
            (Some(days), ..) => days,
            // Java's round trip: without a time, the year comes before the week.
            (None, None, Some(year), month) => first_day(year, month.unwrap_or(1))?,
            (None, _, year, month) => match (self.get('x'), month) {
                (Some(year), _) => {
                    let week = within(self.get('w').unwrap_or(1), 1..=53)?;
                    first_week(within(year, -LAST_YEAR..=LAST_YEAR)?, weeks)? + week * 7 - 7
                }
                (None, Some(month)) => of_month(
                    year.unwrap_or(1970),
                    month,
                    self.get('d').unwrap_or(1),
                    Style::Strict,
                )?,
                (None, None) => time.map(|_| 0)?,
            },
        };
        let time = match time {
            // The midnight at the end of a day that nothing told is the one at its start.
            Some([24, ..]) if date.is_none() => [0; 4],
            time => time.unwrap_or_default(),
        };
        Some((day, time))
    }
}

/// `value` when `range` has it.
fn within(value: i64, range: std::ops::RangeInclusive<i64>) -> Option<i64> {
    range.contains(&value).then_some(value)
}

/// Makes `days` the `date`, unless it is another one already.
fn settle(date: &mut Option<i64>, days: i64) -> Option<()> {
    (*date.get_or_insert(days) == days).then_some(())
}

/// The day, since 1970-01-01, of a date.
fn of_month(year: i64, month: i64, day: i64, style: Style) -> Option<i64> {
    if style == Style::Lenient {
        let months = year * 12 + month - 1;
        let first = u32::try_from(months.rem_euclid(12)).ok()? + 1;
        return Some(days_from_civil(months.div_euclid(12), first, 1) + day - 1);
    }
    let month = u32::try_from(within(month, 1..=12)?).ok()?;
    let day = u32::try_from(within(day, 1..=31)?).ok()?;
    let last = month_length(year, month);
    if day > last && style == Style::Strict {
        return None;
    }
    Some(days_from_civil(year, month, day.min(last)))
}

/// The day, since 1970-01-01, of a day of a year.
fn of_the_year(year: i64, of_year: i64) -> Option<i64> {
    let days = days_from_civil(year, 1, 1) + within(of_year, 1..=366)? - 1;
    (civil_from_days(days).0 == year).then_some(days)
}

/// `days` when it is a day of `month`.
fn in_month(days: i64, month: i64) -> Option<i64> {
    (i64::from(civil_from_days(days).1) == month).then_some(days)
}

/// The first day of the week that `days` is in.
fn start_of_week(days: i64, weeks: Week) -> i64 {
    // 1970-01-01 was a Thursday.
    days - (days + 3 - weeks.starts).rem_euclid(7)
}

/// The week of its month that `days` is in: 0 when the month's first days are too few for a week.
pub(super) fn week_of_month(days: i64, weeks: Week) -> i64 {
    let day = i64::from(civil_from_days(days).2);
    let first = days - day + 1;
    let start = start_of_week(first, weeks);
    let counts = 7 - (first - start) >= weeks.least;
    (days - start) / 7 + i64::from(counts)
}

/// The first day of the first of `weeks` of `year`: the week with January 4th when a week needs four days to count.
pub(super) fn first_week(year: i64, weeks: Week) -> Option<i64> {
    let year = within(year, -LAST_YEAR - 1..=LAST_YEAR + 1)?;
    Some(start_of_week(
        days_from_civil(year, 1, 1) + weeks.least - 1,
        weeks,
    ))
}

/// The first year of the hundred that two digits of a week's year stand for: that of 2000-01-01, which can be 1999.
pub(super) fn first_short_week_year(weeks: Week) -> i64 {
    week_year(days_from_civil(2000, 1, 1), 2000, weeks).unwrap_or(2000)
}

/// The year that the week of `days`, a day of `year`, belongs to.
pub(super) fn week_year(days: i64, year: i64, weeks: Week) -> Option<i64> {
    Some(if days >= first_week(year + 1, weeks)? {
        year + 1
    } else if days < first_week(year, weeks)? {
        year - 1
    } else {
        year
    })
}
