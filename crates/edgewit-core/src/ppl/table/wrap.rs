//! `timewrap` (ADR 0416): the periods of a time column over one another, so that a day stands beside the one before it.
//!
//! As in OpenSearch, the commands after it work on a row for each time of each period, and only the answer has a column
//! for each period.

use std::{
    cmp::Reverse,
    collections::{BTreeSet, HashMap},
};

use serde_json::{Map, Value};

use super::{Table, column};
use crate::{
    mapping::FieldType,
    ppl::{command::Timewrap, illegal},
    search,
    sql::{
        SqlError,
        expression::{Instant, Unit},
        kind::Kind,
    },
};

/// How many periods the last one of the rows is before the reference.
const OFFSET: &str = "__base_offset__";
/// The place of a row's period, 1 for the last.
const PERIOD: &str = "__period__";

const SECOND: i64 = 1_000_000;

/// How long a period is.
#[derive(Debug, Clone, Copy)]
enum Length {
    Seconds(i64),
    /// So many months, and those of one unit, from whose start a time is counted.
    Months(i64, i64),
}

/// A time as the period it is in, and how many seconds it is after that one's start, or that of its unit.
struct Place {
    period: i64,
    after: i64,
}

impl Length {
    fn new(unit: Unit, count: i64) -> Option<Self> {
        let (seconds, months) = match unit {
            Unit::Microsecond => return None,
            Unit::Second => (1, 0),
            Unit::Minute => (60, 0),
            Unit::Hour => (3_600, 0),
            Unit::Day => (86_400, 0),
            Unit::Week => (604_800, 0),
            Unit::Month => (0, 1),
            Unit::Quarter => (0, 3),
            Unit::Year => (0, 12),
        };
        if months > 0 {
            return Some(Self::Months(count.checked_mul(months)?, months));
        }
        count.checked_mul(seconds).map(Self::Seconds)
    }

    /// The start of the unit, or of the period of seconds, that `at` is in.
    fn start(self, at: Instant) -> Option<i64> {
        let seconds = at.micros().div_euclid(SECOND);
        match self {
            Self::Seconds(size) => Some(seconds - seconds % size),
            Self::Months(_, unit) => {
                let months = at.months();
                let start = Instant::of_months(months - months.rem_euclid(unit))?;
                Some(start.micros() / SECOND)
            }
        }
    }

    /// Where `at` is, with the periods counted back from the one of `last`.
    fn place(self, at: Instant, last: Instant) -> Option<Place> {
        let after = at.micros().div_euclid(SECOND) - self.start(at)?;
        let period = match self {
            Self::Seconds(size) => {
                let [at, last] = [at, last].map(|time| time.micros().div_euclid(SECOND));
                (last - at) / size
            }
            Self::Months(size, unit) => numbered(last, size, unit) - numbered(at, size, unit),
        };
        Some(Place {
            period: period + 1,
            after,
        })
    }

    /// How many periods `last` is before `reference`.
    fn before(self, last: Instant, reference: Instant) -> i64 {
        match self {
            Self::Seconds(size) => (reference.micros().div_euclid(SECOND)
                - last.micros().div_euclid(SECOND))
            .div_euclid(size),
            Self::Months(size, unit) => {
                numbered(reference, size, unit) - numbered(last, size, unit)
            }
        }
    }
}

/// The number of the period of `size` months, counted from the year 0, that `at` is in. A year's months are counted from
/// 1 and its quarters from 0, so six months start in December and June, as in OpenSearch.
fn numbered(at: Instant, size: i64, unit: i64) -> i64 {
    let first = i64::from(unit == 1);
    (at.months() + 1970 * 12 + first).div_euclid(size)
}

fn name_of(unit: Unit) -> &'static str {
    match unit {
        Unit::Microsecond => "microsecond",
        Unit::Second => "second",
        Unit::Minute => "minute",
        Unit::Hour => "hour",
        Unit::Day => "day",
        Unit::Week => "week",
        Unit::Month => "month",
        Unit::Quarter => "quarter",
        Unit::Year => "year",
    }
}

/// What the column of the period `back` units before the reference is called.
fn called(wrap: &Timewrap, back: i64) -> String {
    let unit = name_of(wrap.unit);
    if wrap.is_short {
        return format!("s{back}");
    }
    let end = if back.abs() == 1 { "" } else { "s" };
    match back {
        0 => format!("latest_{unit}"),
        1.. => format!("{back}{unit}{end}_before"),
        _ => format!("{}{unit}{end}_after", back.abs()),
    }
}

impl Table {
    /// The rows with their times in the last period, and beside them which period they come from.
    pub(super) fn wrap(mut self, wrap: &Timewrap) -> Result<Self, SqlError> {
        let of = |name: &&super::Column| ![OFFSET, PERIOD].contains(&name.name.as_str());
        let time = self.columns.iter().find(of).cloned();
        let time = time.ok_or_else(|| illegal("timewrap needs a column of times"))?;
        if !matches!(time.kind.core(), "TIMESTAMP" | "DATE") {
            return Err(illegal(format!(
                "timewrap needs a time in the first column, but [{}] is of type {}",
                time.name,
                time.kind.core()
            )));
        }
        let length = Length::new(wrap.unit, wrap.count)
            .ok_or_else(|| illegal("The span of timewrap is too long"))?;
        let mut rows: Vec<(Instant, Map<String, Value>)> = Vec::new();
        for mut row in self.rows {
            let at = row.remove(&time.name).unwrap_or_default();
            if let Some(at) = Instant::read(&time.kind, at) {
                rows.push((at, row));
            }
        }
        let last = rows.iter().map(|(at, _)| *at).max_by_key(|at| at.micros());
        let mut placed = Vec::with_capacity(rows.len());
        if let Some(last) = last {
            let reference = wrap.reference.unwrap_or_else(|| search::now() / 1_000);
            let reference = Instant::of_micros(reference.saturating_mul(SECOND)).unwrap_or(last);
            let offset = length.before(last, reference);
            let start = length.start(last).unwrap_or_default();
            for (at, mut row) in rows {
                let Some(place) = length.place(at, last) else {
                    continue;
                };
                let at = start + place.after;
                let shown = Instant::of_micros(at.saturating_mul(SECOND)).map(Instant::json);
                row.insert(time.name.clone(), shown.unwrap_or_default());
                row.insert(OFFSET.to_owned(), offset.into());
                row.insert(PERIOD.to_owned(), place.period.into());
                placed.push(((at, place.period), row));
            }
        }
        placed.sort_by_key(|(place, _)| *place);
        self.rows = placed.into_iter().map(|(_, row)| row).collect();
        let kept = self.columns.into_iter().filter(|shown| of(&shown));
        let mut columns: Vec<_> = kept.collect();
        columns[0].kind = Kind::TIMESTAMP;
        for name in [OFFSET, PERIOD] {
            columns.push(column(name.to_owned(), FieldType::Long));
        }
        self.available.clone_from(&columns);
        self.columns = columns;
        self.ordered = true;
        self.wrapped = Some(wrap.clone());
        Ok(self)
    }

    /// The table as the answer shows it: after a `timewrap`, a row for each time with a column for each period.
    #[must_use]
    pub fn finished(mut self) -> Self {
        let Some(wrap) = self.wrapped.take() else {
            return self;
        };
        let has = |name: &str| self.columns.iter().any(|shown| shown.name == name);
        let is_whole = has(OFFSET) && has(PERIOD);
        let kept = self.columns.into_iter();
        let mut columns: Vec<_> = kept
            .filter(|shown| ![OFFSET, PERIOD].contains(&shown.name.as_str()))
            .collect();
        let whole = |row: &Map<String, Value>, name: &str| row.get(name).and_then(Value::as_i64);
        let periods = self.rows.iter().filter_map(|row| whole(row, PERIOD));
        let periods: BTreeSet<_> = periods.map(Reverse).collect();
        if !is_whole || periods.is_empty() || columns.is_empty() {
            self.available.clone_from(&columns);
            self.columns = columns;
            return self;
        }
        let time = columns.remove(0);
        let offset = self.rows.iter().find_map(|row| whole(row, OFFSET));
        let names: HashMap<i64, String> = periods
            .iter()
            .map(|Reverse(period)| {
                let back = offset.unwrap_or_default() + period - 1;
                (*period, called(&wrap, back.saturating_mul(wrap.count)))
            })
            .collect();
        let mut shown = vec![time.clone()];
        for Reverse(period) in &periods {
            for value in &columns {
                let name = format!("{}_{}", value.name, names[period]);
                shown.push(column(name, value.kind.clone()));
            }
        }
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut rows: Vec<Map<String, Value>> = Vec::new();
        for mut row in self.rows {
            let Some(period) = whole(&row, PERIOD).and_then(|period| names.get(&period)) else {
                continue;
            };
            let when = row.remove(&time.name).unwrap_or_default();
            let next = rows.len();
            let place = *at.entry(when.to_string()).or_insert(next);
            if place == next {
                rows.push(Map::from_iter([(time.name.clone(), when)]));
            }
            for value in &columns {
                if let Some(found) = row.remove(&value.name) {
                    rows[place].insert(format!("{}_{period}", value.name), found);
                }
            }
        }
        self.available.clone_from(&shown);
        self.columns = shown;
        self.rows = rows;
        self
    }

    /// How many values the answer has, those that are missing too.
    #[must_use]
    pub fn cells(&self) -> usize {
        self.rows.len().saturating_mul(self.columns.len())
    }
}

#[cfg(test)]
mod tests;
