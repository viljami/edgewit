//! What an aggregate knows of a group so far: added row by row, or bucket by bucket from what a search counted.

use std::collections::{BTreeSet, HashSet};

use serde_json::Value;

use super::{
    Bound, Call, Function,
    eval::{Bad, Context},
    moment::{epoch_seconds, micros, of_micros},
    value::Val,
};
use crate::{
    aggs::{
        kahan::Kahan,
        tdigest::{COMPRESSION, Digest},
    },
    sql::{SqlError, kind::Kind, limits},
};

/// About what a text in a list or a set keeps besides its bytes.
const TEXT: usize = 48;

/// How many values `list` gives.
const LISTED: usize = 100;

#[derive(Debug, Clone)]
pub enum Tally {
    Count(u64),
    /// How many numbers, their sum and that of their squares.
    Numbers(u64, Kahan, Kahan),
    /// The one value kept: the least, the greatest, the first or the last.
    One(Val),
    Distinct(HashSet<String>),
    /// The time of the row kept, and its value.
    Timed(Option<(Val, Val)>),
    /// With the most bytes that it kept so far: it grows and shrinks as numbers come.
    Digest(Box<Digest>, usize),
    List(Vec<String>),
    Values(BTreeSet<String>),
    /// As the search answered it.
    Known(Value),
}

/// What a search answered for an aggregate of the rows of a bucket.
#[derive(Debug, Clone, Copy)]
pub struct Answer<'a> {
    pub count: u64,
    /// The answer of its aggregation.
    pub metric: &'a Value,
}

impl Tally {
    /// The tally of no rows.
    #[must_use]
    pub fn new(call: &Call) -> Self {
        match call.aggregate.function {
            Function::Count if call.aggregate.distinct => Self::Distinct(HashSet::new()),
            Function::Count | Function::RowNumber => Self::Count(0),
            Function::Earliest | Function::Latest => Self::Timed(None),
            Function::Sum
            | Function::Avg
            | Function::VarPop
            | Function::VarSamp
            | Function::StddevPop
            | Function::StddevSamp => Self::Numbers(0, Kahan::default(), Kahan::default()),
            Function::Min | Function::Max | Function::First | Function::Last => {
                Self::One(Val::Null)
            }
            Function::Percentile(_) => {
                let digest = Digest::new(COMPRESSION);
                let size = digest.kept_bytes();
                Self::Digest(Box::new(digest), size)
            }
            Function::List => Self::List(Vec::new()),
            Function::Values => Self::Values(BTreeSet::new()),
        }
    }

    /// About how many bytes a tally keeps besides its texts.
    #[must_use]
    pub fn size(&self) -> usize {
        size_of::<Self>()
            + match self {
                Self::Digest(_, most) => *most,
                _ => 0,
            }
    }

    /// Adds the row that `field` reads, and gives how many bytes more that keeps.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed.
    pub fn add(
        &mut self,
        call: &Call,
        context: &Context,
        field: &dyn Fn(&str) -> Value,
    ) -> Result<usize, SqlError> {
        if let Some(filter) = &call.filter
            && !filter.is_met(context, field)?
        {
            return Ok(0);
        }
        let value = |of: &Option<Bound>| match of {
            None => Ok(Val::Bool(true)),
            Some(of) => of
                .value(context, field)
                .map_err(|bad: Bad| bad.error(context.dialect)),
        };
        if let Self::Timed(kept) = self {
            return Ok(timed(
                kept,
                call,
                value(&call.time)?,
                value(&call.argument)?,
            ));
        }
        let value = value(&call.argument)?;
        Ok(if value.is_null() {
            0
        } else {
            self.take(call.aggregate.function, value)
        })
    }

    /// Adds `value`, and gives how many bytes more that keeps.
    fn take(&mut self, function: Function, value: Val) -> usize {
        match self {
            Self::Count(count) => *count += 1,
            Self::Numbers(count, sum, squares) => {
                if let Some(number) = number(&value) {
                    *count += 1;
                    sum.add(number);
                    squares.add(number * number);
                }
            }
            Self::One(kept) => {
                let is_better = match function {
                    Function::First => kept.is_null(),
                    Function::Last => true,
                    _ => {
                        let order = value.compare(kept);
                        kept.is_null()
                            || order.is_some_and(|order| {
                                if function == Function::Min {
                                    order.is_lt()
                                } else {
                                    order.is_gt()
                                }
                            })
                    }
                };
                if is_better {
                    let before = kept.size();
                    *kept = value;
                    return kept.size().saturating_sub(before);
                }
            }
            Self::Distinct(seen) => {
                let text = value.text();
                let size = TEXT + text.len();
                if seen.insert(text) {
                    return size;
                }
            }
            Self::Digest(digest, most) => {
                if let Some(number) = number(&value) {
                    digest.add(number, 1.0);
                    let grown = digest.kept_bytes().saturating_sub(*most);
                    *most += grown;
                    return grown;
                }
            }
            Self::List(list) => {
                if list.len() < LISTED {
                    let text = value.text();
                    let size = TEXT + text.len();
                    list.push(text);
                    return size;
                }
            }
            Self::Values(values) => {
                if limits::node()
                    .values
                    .is_some_and(|most| values.len() >= most)
                {
                    return 0;
                }
                let text = value.text();
                let size = TEXT + text.len();
                if values.insert(text) {
                    return size;
                }
            }
            Self::Known(_) | Self::Timed(_) => {}
        }
        0
    }

    /// Adds the rows of a bucket. A distinct count and a percentile cannot be added to another: they are of one bucket.
    pub fn merge(&mut self, call: &Call, answer: Answer) {
        let metric = answer.metric;
        let of = |name: &str| metric[name].as_f64().unwrap_or_default();
        match self {
            Self::Count(count) => {
                *count += match call.argument {
                    None => answer.count,
                    Some(_) => whole(&metric["value"]),
                };
            }
            Self::Numbers(count, sum, squares) => {
                *count += whole(&metric["count"]);
                sum.add(of("sum"));
                squares.add(of("sum_of_squares"));
            }
            Self::One(_) => {
                if let Some(value) = metric["value"].as_f64() {
                    self.take(call.aggregate.function, of_number(&call.kind, value));
                }
            }
            Self::Distinct(_) => *self = Self::Known(whole(&metric["value"]).into()),
            Self::Digest(..) => {
                let value = metric["values"]
                    .as_object()
                    .and_then(|of| of.values().next());
                let value = value.and_then(Value::as_f64);
                *self = Self::Known(
                    value
                        .map_or(Val::Null, |value| of_number(&call.kind, value))
                        .json(&call.kind),
                );
            }
            Self::List(_) | Self::Values(_) | Self::Known(_) | Self::Timed(_) => {}
        }
    }

    /// The value of the aggregate `call`.
    #[must_use]
    pub fn value(&self, call: &Call) -> Value {
        let texts = |texts: Vec<Value>| match texts.len() {
            0 => Value::Null,
            _ => Value::Array(texts),
        };
        let found = match self {
            Self::Count(count) => return (*count).into(),
            Self::Distinct(seen) => return seen.len().into(),
            Self::List(list) => return texts(list.iter().cloned().map(Value::from).collect()),
            Self::Values(values) => {
                return texts(values.iter().cloned().map(Value::from).collect());
            }
            Self::Known(value) => return value.clone(),
            Self::One(value) => value.clone(),
            Self::Timed(kept) => {
                let value = kept.as_ref().map(|(_, value)| value.clone());
                value.unwrap_or(Val::Null)
            }
            Self::Digest(digest, _) => {
                let Function::Percentile(percent) = call.aggregate.function else {
                    return Value::Null;
                };
                of_number(&call.kind, digest.clone().quantile(percent.value() / 100.0))
            }
            Self::Numbers(0, ..) => {
                if call.aggregate.function == Function::Sum && call.is_zero {
                    of_number(&call.kind, 0.0)
                } else {
                    Val::Null
                }
            }
            Self::Numbers(count, sum, squares) => {
                let number = computed(call.aggregate.function, *count, sum.value, squares.value);
                number.map_or(Val::Null, |number| of_number(&call.kind, number))
            }
        };
        found.json(&call.kind)
    }
}

/// Keeps `value` where `time` is before or after that of the row kept, as `call` asks for, and gives how many bytes more
/// that keeps. Among the rows of an index, one without a time counts where no other is, and a missing value is a value.
fn timed(kept: &mut Option<(Val, Val)>, call: &Call, time: Val, value: Val) -> usize {
    if !call.is_zero && (time.is_null() || value.is_null()) {
        return 0;
    }
    let is_kept = match kept {
        None => true,
        Some((before, _)) if before.is_null() => !time.is_null(),
        Some((before, _)) => time.compare(before).is_some_and(|order| {
            if call.aggregate.function == Function::Earliest {
                order.is_lt()
            } else {
                order.is_gt()
            }
        }),
    };
    if !is_kept {
        return 0;
    }
    let size = |kept: &Option<(Val, Val)>| {
        let kept = kept.as_ref();
        kept.map_or(0, |(time, value)| time.size() + value.size())
    };
    let before = size(kept);
    *kept = Some((time, value));
    size(kept).saturating_sub(before)
}

/// The count that a search answered, `0` where it answered none.
fn whole(count: &Value) -> u64 {
    num_traits::AsPrimitive::as_(count.as_f64().unwrap_or_default())
}

/// The value of `function` on `count` numbers, one or more, with the sum `sum` and the sum of squares `squares`.
fn computed(function: Function, count: u64, sum: f64, squares: f64) -> Option<f64> {
    let count = num_traits::AsPrimitive::<f64>::as_(count);
    let spread = squares - sum * sum / count;
    let population = || (spread / count).max(0.0);
    let sample = || (count > 1.0).then(|| (spread / (count - 1.0)).max(0.0));
    match function {
        Function::Avg => Some(sum / count),
        Function::VarPop => Some(population()),
        Function::VarSamp => sample(),
        Function::StddevPop => Some(population().sqrt()),
        Function::StddevSamp => sample().map(f64::sqrt),
        _ => Some(sum),
    }
}

/// The number that `value` is, or that its text writes; a time by its milliseconds.
fn number(value: &Val) -> Option<f64> {
    match value {
        Val::Stamp(stamp) => Some(epoch_seconds(*stamp) * 1000.0),
        Val::Date(date) => Some(epoch_seconds(date.at(0, 0, 0, 0)) * 1000.0),
        Val::Time(time) => {
            let day = jiff::civil::Date::constant(1970, 1, 1);
            Some(num_traits::AsPrimitive::<f64>::as_(micros(day.to_datetime(*time))) / 1000.0)
        }
        Val::Text(text) => text.trim().parse().ok(),
        other => other.number(),
    }
}

/// `number` as a value of the type `kind`: a whole number, or the time at so many milliseconds.
#[must_use]
pub(super) fn of_number(kind: &Kind, number: f64) -> Val {
    if !number.is_finite() {
        return Val::Null;
    }
    if kind.is_whole() {
        return Val::Whole(num_traits::AsPrimitive::<i64>::as_(number.round()));
    }
    // Milliseconds are whole, but for a mean, whose fraction goes.
    let stamp = || {
        let millis = num_traits::AsPrimitive::<i64>::as_(number.floor());
        millis.checked_mul(1000).and_then(of_micros)
    };
    match kind.core() {
        "TIMESTAMP" => stamp().into(),
        "DATE" => stamp().map(jiff::civil::DateTime::date).into(),
        "TIME" => stamp().map(jiff::civil::DateTime::time).into(),
        _ => Val::real(number),
    }
}

#[cfg(test)]
mod tests;
