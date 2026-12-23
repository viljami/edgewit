//! Parent pipelines: a value more in each bucket around them, or fewer buckets, or another order, as OpenSearch's
//! pipeline aggregators do it.

use std::cmp::Ordering;

use serde_json::Value;

use super::{Kind, Model, Pipeline, buckets::Row, path::Path, with_meta};
use crate::{
    aggs::{
        composite, moving,
        render::number,
        request::{Agg, AggKind},
        script::{Script, Val},
    },
    error::{ErrorKind, IndexError},
};

/// Runs `pipeline`, the sub-aggregation `agg`, on `rows`, the buckets of its parent, whose sub-aggregations come with
/// it.
pub(super) fn run(
    agg: &Agg,
    pipeline: &Pipeline,
    parent: (&Agg, &[Agg]),
    rows: &mut Vec<Row>,
) -> Result<(), IndexError> {
    let column = |path: &str, insert_zeros: bool| -> Result<Vec<Option<f64>>, IndexError> {
        let path = Path::read(path)?;
        rows.iter()
            .map(|row| path.value(parent, &row.bucket, insert_zeros))
            .collect()
    };
    let only = |insert_zeros| {
        let path = pipeline.paths.first().map_or("", |(_, path)| path.as_str());
        column(path, insert_zeros)
    };
    let zeros = pipeline.insert_zeros;
    let values = match &pipeline.kind {
        Kind::BucketSelector(script) => {
            let vars = vars(pipeline, rows.len(), &column)?;
            let mut keeps = Vec::with_capacity(rows.len());
            for vars in vars {
                keeps.push(selected(script, vars)?);
            }
            let mut keeps = keeps.into_iter();
            rows.retain(|_| keeps.next().unwrap_or(false));
            return Ok(());
        }
        Kind::BucketSort {
            descending,
            from,
            size,
        } => {
            let columns = pipeline
                .paths
                .iter()
                .map(|(_, path)| match path.as_str() {
                    "_key" => Ok(Sorted::Keys),
                    path => column(path, zeros).map(Sorted::Values),
                })
                .collect::<Result<Vec<_>, _>>()?;
            return sort(
                rows,
                &columns,
                (parent.0, descending, zeros),
                (*from, *size),
            );
        }
        Kind::BucketScript(script) => vars(pipeline, rows.len(), &column)?
            .into_iter()
            .map(|vars| {
                let is_gap = vars.iter().any(|(_, value)| match value {
                    Val::Num(value) => value.is_nan(),
                    _ => true,
                });
                if is_gap && !zeros {
                    return Ok(None);
                }
                match script.run(vars, &[]) {
                    Ok(Val::Null) => Ok(None),
                    result => result.and_then(Val::number).map(Some),
                }
                .map_err(|failure| IndexError::script(script, failure.cause()))
            })
            .collect::<Result<_, _>>()?,
        Kind::MovingFn {
            script,
            window,
            shift,
        } => moving_fn(&only(zeros)?, script, *window, *shift)?,
        Kind::CumulativeSum => cumulative_sum(&only(true)?),
        Kind::Derivative { .. } => derivative(&only(zeros)?),
        Kind::SerialDiff { lag } => serial_diff(&only(zeros)?, *lag),
        Kind::MovingAvg { model, window } => moving_avg(&only(zeros)?, *model, *window),
        Kind::Sibling(_) => return Ok(()),
    };
    let unit = match pipeline.kind {
        Kind::Derivative { unit } => unit,
        _ => None,
    };
    let mut last_key = f64::NAN;
    for (row, value) in rows.iter_mut().zip(values) {
        let key = row.bucket.get("key").and_then(Value::as_f64);
        let key = key.unwrap_or(f64::NAN);
        if let Some(value) = value {
            let mut shown = pipeline.single(value);
            let units = unit.map_or(f64::NAN, |unit| (key - last_key) / unit);
            if units > 0.0 {
                pipeline.add(&mut shown, "normalized_value", value / units);
            }
            row.bucket.insert(agg.name.clone(), with_meta(agg, shown));
        }
        last_key = key;
    }
    Ok(())
}

/// A number for each bucket; `None` for a path that leads to nothing there.
type Column = Vec<Option<f64>>;

/// The variables of a script in each of `count` buckets, by what `column` reads at the paths.
fn vars(
    pipeline: &Pipeline,
    count: usize,
    column: &dyn Fn(&str, bool) -> Result<Column, IndexError>,
) -> Result<Vec<Vec<(String, Val)>>, IndexError> {
    let mut vars = vec![Vec::new(); count];
    for (name, path) in &pipeline.paths {
        for (vars, value) in vars.iter_mut().zip(column(path, pipeline.insert_zeros)?) {
            vars.push((name.clone(), value.map_or(Val::Null, Val::Num)));
        }
    }
    Ok(vars)
}

/// Whether `script` keeps a bucket with `vars`; an `expression` does with 1.
fn selected(script: &Script, vars: Vec<(String, Val)>) -> Result<bool, IndexError> {
    use crate::aggs::script::{Failure, Lang};
    match (script.run(vars, &[]), script.lang) {
        (Ok(Val::Bool(keeps)), _) => Ok(keeps),
        (Ok(Val::Num(value)), Lang::Expression) => Ok(number(value) == number(1.0)),
        (Ok(_), _) => Err(Failure::Type),
        (Err(failure), _) => Err(failure),
    }
    .map_err(|failure| IndexError::script(script, failure.cause()))
}

fn derivative(values: &[Option<f64>]) -> Column {
    let mut last = None;
    values
        .iter()
        .map(|&value| {
            let previous = std::mem::replace(&mut last, value);
            Some(value? - previous?)
        })
        .collect()
}

fn cumulative_sum(values: &[Option<f64>]) -> Column {
    let mut sum = 0.0;
    values
        .iter()
        .map(|value| {
            sum += value.filter(|value| value.is_finite()).unwrap_or(0.0);
            Some(sum)
        })
        .collect()
}

/// Each value less the one `lag` buckets before it, where both are there.
fn serial_diff(values: &[Option<f64>], lag: usize) -> Column {
    let known = |at: usize| values[at].filter(|value| !value.is_nan());
    (0..values.len())
        .map(|at| Some(known(at)? - known(at.checked_sub(lag)?)?))
        .collect()
}

fn moving_avg(values: &[Option<f64>], model: Model, window: usize) -> Column {
    let mut seen: Vec<f64> = Vec::new();
    values
        .iter()
        .map(|value| {
            let value = value.filter(|value| !value.is_nan())?;
            let average = (!seen.is_empty()).then(|| model.next(&seen));
            seen.push(value);
            if seen.len() > window {
                seen.remove(0);
            }
            average
        })
        .collect()
}

fn moving_fn(
    values: &[Option<f64>],
    script: &Script,
    window: usize,
    shift: i64,
) -> Result<Column, IndexError> {
    let known = |value: &Option<f64>| value.filter(|value| !value.is_nan());
    let seen: Vec<f64> = values.iter().filter_map(known).collect();
    let clamp = |at: i64| usize::try_from(at.max(0)).unwrap_or(0).min(seen.len());
    let width = i64::try_from(window).unwrap_or(i64::MAX);
    let mut index = 0_i64;
    values
        .iter()
        .map(|value| {
            if known(value).is_none() {
                return Ok(None);
            }
            let from = clamp(index.saturating_sub(width).saturating_add(shift));
            let to = clamp(index.saturating_add(shift));
            index += 1;
            script
                .run(Vec::new(), &seen[from.min(to)..to])
                .and_then(Val::number)
                .map(Some)
                .map_err(|failure| IndexError::script(script, failure.cause()))
        })
        .collect()
}

/// What `bucket_sort` compares.
enum Sorted {
    Keys,
    Values(Column),
}

/// Sorts `rows` by `columns`, leaves out those without a value to sort by unless `zeros`, and keeps `size` after `from`.
fn sort(
    rows: &mut Vec<Row>,
    columns: &[Sorted],
    (parent, descending, zeros): (&Agg, &[bool], bool),
    (from, size): (usize, Option<usize>),
) -> Result<(), IndexError> {
    let mut entries: Vec<(Row, Vec<Option<Value>>)> = Vec::with_capacity(rows.len());
    for (at, row) in std::mem::take(rows).into_iter().enumerate() {
        let mut values = Vec::with_capacity(columns.len());
        for column in columns {
            values.push(match column {
                Sorted::Keys => Some(sort_key(parent, &row)?),
                Sorted::Values(column) => match column[at] {
                    None if !zeros => {
                        return Err(IndexError::of(
                            ErrorKind::NullPointerException,
                            "a bucket has no result for a sort of [bucket_sort]",
                        ));
                    }
                    value => value.filter(|value| !value.is_nan()).map(number),
                },
            });
        }
        if columns.is_empty() || values.iter().any(Option::is_some) {
            entries.push((row, values));
        }
    }
    entries.sort_by(|(_, a), (_, b)| {
        a.iter()
            .zip(b)
            .zip(descending)
            .map(|((a, b), descending)| match (a, b) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => {
                    let order = compare(a, b);
                    if *descending { order.reverse() } else { order }
                }
            })
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
    });
    rows.extend(
        entries
            .into_iter()
            .map(|(row, _)| row)
            .skip(from)
            .take(size.unwrap_or(usize::MAX)),
    );
    Ok(())
}

/// The key of a bucket of `parent` to sort by: a number, text, or a `composite`'s values in the order of its sources.
fn sort_key(parent: &Agg, row: &Row) -> Result<Value, IndexError> {
    match (row.bucket.get("key"), &row.name) {
        (Some(Value::Object(key)), _) => match &parent.kind {
            AggKind::Composite(composite) => {
                let names = composite.sources.iter().map(|source| &source.name);
                Ok(names.map(|name| key.get(name).cloned()).collect())
            }
            _ => Ok(Value::Null),
        },
        (Some(Value::Array(_)), _) => Err(IndexError::of(
            ErrorKind::ClassCastException,
            "buckets with several values in their key cannot be sorted by [_key]",
        )),
        (Some(key), _) => Ok(key.clone()),
        (None, name) => Ok(name.clone().unwrap_or_default().into()),
    }
}

fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => {
            let orders = a.iter().zip(b).map(|(a, b)| compare(a, b));
            orders.fold(Ordering::Equal, Ordering::then)
        }
        _ => composite::value_order(Some(a), Some(b)),
    }
}

impl Model {
    /// The model's average of `values`, oldest first, as OpenSearch's `MovAvgModel::next`.
    fn next(self, values: &[f64]) -> f64 {
        match self {
            Self::Simple => moving::unweighted_avg(values),
            Self::Linear => moving::linear_weighted_avg(values),
            Self::Ewma { alpha } => moving::ewma(values, alpha),
        }
    }
}
