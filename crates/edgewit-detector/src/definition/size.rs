//! How many rows a definition looks at, learns from and looks ahead.

use super::{FEWEST_ROWS, Purpose};
use crate::{Refusal, fields::Fields};

/// The most rows that are looked at together, the most to learn from at the start, and the most to look ahead.
const MOST_SHINGLES: i64 = 128;
const MOST_HISTORY: i64 = 10_000;
const MOST_HORIZON: i64 = 384;

const SHINGLES: i64 = 8;

/// How many rows a forecaster looks ahead, if it says so.
pub(super) fn horizon(purpose: Purpose, fields: &Fields) -> Result<Option<usize>, Refusal> {
    if purpose == Purpose::Detect {
        return Ok(None);
    }
    let Some(horizon) = fields.whole("horizon")? else {
        return Ok(None);
    };
    let given = usize::try_from(horizon).ok();
    let given = given.filter(|_| (1..=MOST_HORIZON).contains(&horizon));
    given.map(Some).ok_or_else(|| {
        let reason = format!(
            "Horizon size must be a positive integer no larger than {MOST_HORIZON}. Got {horizon}"
        );
        Refusal::issue("horizon", reason)
    })
}

/// How many rows are looked at together: as said, or what the season and the `horizon` ask for.
pub(super) fn shingles(
    purpose: Purpose,
    fields: &Fields,
    horizon: Option<usize>,
) -> Result<usize, Refusal> {
    let least = purpose.least_shingles();
    let between = |name: &'static str, label: &str, most: i64, least: i64| {
        let value = fields.whole(name)?;
        match value {
            Some(value) if !(least..=most).contains(&value) => Err(Refusal::issue(
                name,
                format!("{label} must be between {least} and {most}. Got {value}."),
            )),
            value => Ok(value),
        }
    };
    let shingles = between(
        "shingle_size",
        "Suggested shingle size",
        MOST_SHINGLES,
        least,
    )?;
    let season = between(
        "suggested_seasonality",
        "Suggested seasonality",
        2 * MOST_SHINGLES,
        2 * least,
    )?;
    let season = season.map(|season| season / 2);
    let suggested = match purpose {
        Purpose::Detect => season.unwrap_or(SHINGLES),
        Purpose::Forecast => {
            let ahead = horizon.and_then(|horizon| i64::try_from(horizon / 3).ok());
            SHINGLES
                .max(season.unwrap_or_default())
                .max(ahead.unwrap_or_default())
        }
    };
    Ok(usize::try_from(shingles.unwrap_or(suggested)).unwrap_or(1))
}

/// How many rows it learns from at the start.
pub(super) fn history(fields: &Fields, shingles: usize) -> Result<usize, Refusal> {
    match fields.whole("history")? {
        None => Ok(FEWEST_ROWS + shingles),
        Some(history) if (1..=MOST_HISTORY).contains(&history) => {
            Ok(usize::try_from(history).unwrap_or(FEWEST_ROWS))
        }
        Some(_) => {
            let reason = format!("We cannot look back more than {MOST_HISTORY} intervals.");
            Err(Refusal::issue("history", reason))
        }
    }
}
