//! Which buckets can be made of the buckets of another job (ADR 0481).

use serde_json::Value;

use super::target::owners;
use crate::{
    aggs::{
        calendar::{self, DAY},
        request::{Calendar, Interval},
    },
    catalog::IndexMeta,
    rollup::Job,
};

/// How long a bucket is.
#[derive(Clone, Copy)]
enum Width {
    Millis(i64),
    /// The months of a calendar unit, which differ in length.
    Months(i64),
}

impl Width {
    fn of(interval: Interval) -> Self {
        match interval {
            Interval::Fixed(millis) => Self::Millis(millis),
            Interval::Calendar(Calendar::Minute) => Self::Millis(calendar::MINUTE),
            Interval::Calendar(Calendar::Hour) => Self::Millis(calendar::HOUR),
            Interval::Calendar(Calendar::Day) => Self::Millis(DAY),
            Interval::Calendar(Calendar::Week) => Self::Millis(7 * DAY),
            Interval::Calendar(Calendar::Month) => Self::Months(1),
            Interval::Calendar(Calendar::Quarter) => Self::Months(3),
            Interval::Calendar(Calendar::Year) => Self::Months(12),
        }
    }

    /// Whether some buckets of the width `source` fill one of this width.
    fn holds(self, source: Self) -> bool {
        let is_multiple = |wide: i64, narrow: i64| wide > narrow && wide % narrow == 0;
        match (self, source) {
            (Self::Millis(wide), Self::Millis(narrow))
            | (Self::Months(wide), Self::Months(narrow)) => is_multiple(wide, narrow),
            // A month begins with a day.
            (Self::Months(_), Self::Millis(narrow)) => DAY % narrow == 0,
            (Self::Millis(_), Self::Months(_)) => false,
        }
    }
}

/// Refuses `job` when its buckets cannot be made of those that the rollup index `index` has.
pub fn check(index: &IndexMeta, job: &Job) -> Result<(), String> {
    let Some((wanted, width)) = interval(&job.render(None)) else {
        return Ok(());
    };
    for (_, made) in owners(index) {
        if let Some((source, narrow)) = interval(made)
            && !width.holds(narrow)
        {
            return Err(format!(
                "Target interval [{wanted}] must be an exact multiple of source interval [{source}]"
            ));
        }
    }
    Ok(())
}

/// The interval of the dates of a rendered job, as given and as a width. An interval that cannot be read has none: the
/// search says what is wrong with it.
fn interval(job: &Value) -> Option<(String, Width)> {
    let dates = &job["dimensions"][0]["date_histogram"];
    ["fixed_interval", "calendar_interval"]
        .into_iter()
        .find_map(|kind| {
            let given = dates[kind].as_str()?;
            let interval = calendar::parse(kind, given).ok()?;
            Some((given.to_owned(), Width::of(interval)))
        })
}

#[cfg(test)]
mod tests;
