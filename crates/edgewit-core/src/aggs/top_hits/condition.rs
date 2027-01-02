//! The query that selects the documents of a bucket, for the `top_hits` inside it.

use num_traits::AsPrimitive;
use serde_json::{Map, Value, json};

use crate::{
    aggs::{
        grid::Cells,
        request::{Agg, AggKind},
        values::{Typed, Val},
    },
    date_format,
    geo::{self, bounds::Bounds, shape},
    ip, json_tree,
    mapping::DEFAULT_DATE_FORMAT,
    restrict::Masked,
    search::{self, query::Query, showing},
};

/// The query that selects the documents of the bucket at `place`, from what made it or from its rendered key.
pub(super) fn condition(
    agg: &Agg,
    place: usize,
    bucket: &Value,
    length: Option<&str>,
    masks: &[Masked],
) -> Option<Query> {
    match &agg.kind {
        AggKind::Filter(query) => return Some((**query).clone()),
        AggKind::Filters(filters) => return Some(filters.query(place)),
        AggKind::Adjacency(matrix) => return Some(matrix.query(bucket.get("key")?.as_str()?)),
        _ => {}
    }
    query(&condition_dsl(agg, bucket, length, masks)?)
}

/// The query that `dsl` says.
pub(super) fn query(dsl: &Value) -> Option<Query> {
    let node = json_tree::parse(&dsl.to_string()).ok()?;
    search::query::parse(&node).ok()
}

/// The query, as query DSL, that selects the documents of `bucket`, from its rendered key: a `term` for a `terms` bucket,
/// a `range` for a histogram or range bucket, no value for a `missing`. The bucket of the `missing` value has the
/// documents without one too. `length` is how long each bucket of an `auto_date_histogram` is ([`length`]), and `masks` show the user
/// the key of a keyword.
#[must_use]
pub fn condition_dsl(
    agg: &Agg,
    bucket: &Value,
    length: Option<&str>,
    masks: &[Masked],
) -> Option<Value> {
    let field = agg.source.field.as_deref()?;
    if bucket.get("doc_count") == Some(&json!(0)) {
        // Values that `hard_bounds` left out may lie in it.
        return Some(json!({"match_none": {}}));
    }
    let found = with_value(agg, field, (bucket, length), masks)?;
    let missing = agg.source.missing.as_ref();
    Some(
        if missing.is_some_and(|missing| holds(agg, bucket, length, missing)) {
            json!({"bool": {"should": [found, without(field)]}})
        } else {
            found
        },
    )
}

/// How long each bucket of the rendered aggregation `shown` is, such as `30m`, if it says so.
#[must_use]
pub fn length(shown: Option<&Value>) -> Option<String> {
    Some(shown?.get("interval")?.as_str()?.to_owned())
}

/// The documents without a value in `field`.
fn without(field: &str) -> Value {
    json!({"bool": {"must_not": [{"exists": {"field": field}}]}})
}

/// The documents with a value of `field` in `bucket`.
fn with_value(
    agg: &Agg,
    field: &str,
    (bucket, length): (&Value, Option<&str>),
    masks: &[Masked],
) -> Option<Value> {
    if matches!(agg.kind, AggKind::Missing) {
        return Some(if agg.source.missing.is_some() {
            json!({"match_none": {}})
        } else {
            without(field)
        });
    }
    let key = bucket.get("key");
    if agg.source.has_missing && key == Some(&Value::Null) {
        // `missing_bucket` of a `composite`.
        return Some(without(field));
    }
    let range = |gte: Option<Value>, lt: Option<Value>, format: Option<&str>| {
        let mut bounds = Map::new();
        bounds.extend(gte.map(|gte| ("gte".to_owned(), gte)));
        bounds.extend(lt.map(|lt| ("lt".to_owned(), lt)));
        bounds.extend(format.map(|format| ("format".to_owned(), json!(format))));
        json!({"range": {field: bounds}})
    };
    Some(match &agg.kind {
        AggKind::Terms { .. } | AggKind::RareTerms(_) | AggKind::Significant(_) => {
            let value = match (bucket.get("key_as_string"), key?) {
                // Boolean keys show as 0 and 1, with the value as text.
                (Some(Value::String(text)), Value::Number(_))
                    if text == "true" || text == "false" =>
                {
                    json!(text == "true")
                }
                (_, key) => key.clone(),
            };
            showing::dsl(masks, field, &value)
        }
        AggKind::Histogram { interval, .. } => {
            let start = key?.as_f64()?;
            range(Some(json!(start)), Some(json!(start + interval)), None)
        }
        AggKind::DateHistogram { .. } => {
            let start = key?.as_i64()?;
            let end = agg.kind.rounding()?.next(start);
            range(Some(json!(start)), Some(json!(end)), Some("epoch_millis"))
        }
        AggKind::AutoDates(asked) => {
            let start = key?.as_i64()?;
            let end = asked.end(start, length?)?;
            range(Some(json!(start)), Some(json!(end)), Some("epoch_millis"))
        }
        AggKind::GeoDistance(rings) => rings.condition(field, bucket),
        AggKind::Grid(cells) => {
            let bounds = cells.bounds.map(|bounds| {
                let Bounds {
                    top,
                    left,
                    bottom,
                    right,
                } = bounds;
                json!({"top": top, "left": left, "bottom": bottom, "right": right})
            });
            json!({"_geo_bucket": {
                "field": field, "cell": {"grid": cells.name(), "key": key?, "bounds": bounds},
            }})
        }
        AggKind::IpRange(_) => range(bucket.get("from").cloned(), bucket.get("to").cloned(), None),
        AggKind::Range { .. } => range(
            bucket.get("from").cloned(),
            bucket.get("to").cloned(),
            bucket
                .get("from_as_string")
                .or(bucket.get("to_as_string"))
                .map(|_| "epoch_millis"),
        ),
        _ => return None,
    })
}

/// Whether the value `missing`, which documents without one count as, is in `bucket`.
fn holds(agg: &Agg, bucket: &Value, length: Option<&str>, missing: &Value) -> bool {
    let text = missing
        .as_str()
        .map_or_else(|| missing.to_string(), str::to_owned);
    let number = || text.parse().ok().or_else(|| moment(&text));
    let between = |number: f64| {
        let bound = |name: &str| bucket[name].as_f64();
        bound("from").is_none_or(|from| number >= from) && bound("to").is_none_or(|to| number < to)
    };
    let key = &bucket["key"];
    let place = || geo::parse_any(&text.as_str().into()).ok();
    match &agg.kind {
        AggKind::Terms { .. } | AggKind::RareTerms(_) | AggKind::Significant(_) => match key {
            Value::String(key) => {
                *key == text || ip::encode(key).is_some_and(|key| ip::encode(&text) == Some(key))
            }
            _ => bucket["key_as_string"] == text.as_str() || number() == key.as_f64(),
        },
        AggKind::Histogram { interval, .. } => {
            let start = key.as_f64();
            let is_in = |start: f64, number: f64| number >= start && number < start + interval;
            start
                .zip(number())
                .is_some_and(|(start, number)| is_in(start, number))
        }
        AggKind::DateHistogram { .. } => {
            let start = key.as_i64();
            let end = start
                .zip(agg.kind.rounding())
                .map(|(start, rounding)| rounding.next(start));
            start
                .zip(end)
                .zip(number())
                .is_some_and(|((start, end), number)| {
                    number >= as_f64(start) && number < as_f64(end)
                })
        }
        AggKind::AutoDates(asked) => {
            let start = key.as_i64();
            let end = start
                .zip(length)
                .and_then(|(start, length)| asked.end(start, length));
            start
                .zip(end)
                .zip(number())
                .is_some_and(|((start, end), number)| {
                    number >= as_f64(start) && number < as_f64(end)
                })
        }
        AggKind::Range { .. } => number().is_some_and(between),
        AggKind::IpRange(_) => {
            let bound = |name: &str| bucket[name].as_str().and_then(ip::encode);
            ip::encode(&text).is_some_and(|missing| {
                bound("from").is_none_or(|from| missing >= from)
                    && bound("to").is_none_or(|to| missing < to)
            })
        }
        AggKind::GeoDistance(rings) => {
            place().is_some_and(|place| between(rings.distance.to(&place)))
        }
        AggKind::Grid(cells) => match place() {
            Some(place) => *key == cells.grid.name(cells.grid.cell(&place, cells.precision)),
            None => reaches(cells, key, missing).unwrap_or(false),
        },
        _ => false,
    }
}

/// Whether the shape `missing` reaches the cell called `key`.
fn reaches(cells: &Cells, key: &Value, missing: &Value) -> Option<bool> {
    let Val::Text(code) = Typed::Pieces.read(missing)? else {
        return None;
    };
    let (precision, cell) = cells.grid.named(key.as_str()?)?;
    let grid = cells.grid;
    let cells = shape::cells::Cells { grid, precision };
    Some(cells.reaches(cell, &shape::pieces::decode(&code), None))
}

/// The date `text` in milliseconds.
fn moment(text: &str) -> Option<f64> {
    date_format::millis(DEFAULT_DATE_FORMAT, &text.into()).map(as_f64)
}

fn as_f64(millis: i64) -> f64 {
    millis.as_()
}

#[cfg(test)]
mod tests;
