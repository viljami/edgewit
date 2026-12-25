//! `minimum_should_match`: how many clauses of several must match.
//! <https://docs.opensearch.org/3.10/query-dsl/minimum-should-match/>

use super::{compile::Context, uncreated};
use crate::error::{ErrorKind, IndexError};

/// How many of `count` clauses must match by `spec`, as OpenSearch's `Queries.calculateMinShouldMatch`: a whole number or a
/// percentage, a negative one counting down from all; or several of these, each for more clauses than the number before
/// its `<`, such as `2<-25% 9<-3`. It may be more than `count`, and then nothing matches.
///
/// # Errors
///
/// Java's words for a number that is none.
pub fn parse(spec: &str, count: usize) -> Result<usize, IndexError> {
    let count = i32::try_from(count).unwrap_or(i32::MAX);
    let spec = spec.trim();
    let least = if spec.contains('<') {
        conditional(spec, count)?
    } else {
        simple(spec, count)?
    };
    Ok(usize::try_from(least).unwrap_or(0))
}

/// [`parse`] for a query on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a number that is none.
pub fn required(ctx: &Context<'_>, spec: &str, count: usize) -> Result<usize, IndexError> {
    parse(spec, count).map_err(|why| uncreated::by(ctx, why))
}

/// Whether one clause of `count` is enough by `spec`; not when it cannot be read, so that it is refused where it stands.
#[must_use]
pub fn is_any_enough(spec: &str, count: usize) -> bool {
    parse(spec, count).is_ok_and(|least| least <= 1)
}

/// As [`parse`], with none for a `spec` that cannot be read, which [`required`] refuses.
#[must_use]
pub fn minimum_should_match(spec: &str, count: usize) -> usize {
    parse(spec, count).unwrap_or(0)
}

/// The last condition of `spec` that `count` is over; every clause must match below the first.
fn conditional(spec: &str, count: i32) -> Result<i32, IndexError> {
    let parts: Vec<&str> = spec.split('<').map(str::trim).collect();
    let mut least = count;
    for condition in parts.join("<").split(' ') {
        let mut parts = condition.split('<');
        if count <= whole(parts.next().unwrap_or_default())? {
            break;
        }
        let part = parts.next().filter(|part| !part.is_empty());
        let part = part.ok_or_else(|| {
            let why = "Index 1 out of bounds for length 1";
            IndexError::of(ErrorKind::ArrayIndexOutOfBoundsException, why)
        })?;
        least = simple(part, count)?;
    }
    Ok(least)
}

fn simple(spec: &str, count: i32) -> Result<i32, IndexError> {
    let (part, number) = if spec.contains('%') {
        // The last character is the sign, or what is left is no number.
        let mut digits = spec.chars();
        digits.next_back();
        let percent = whole(digits.as_str())?;
        let share = i64::from(count) * i64::from(percent) / 100;
        let share = share.clamp(i32::MIN.into(), i32::MAX.into());
        (i32::try_from(share).unwrap_or_default(), percent)
    } else {
        let number = whole(spec)?;
        (number, number)
    };
    let least = if number < 0 {
        count.saturating_add(part)
    } else {
        part
    };
    Ok(least.max(0))
}

fn whole(text: &str) -> Result<i32, IndexError> {
    text.parse().map_err(|_| IndexError::number_format(text))
}

#[cfg(test)]
mod tests;
