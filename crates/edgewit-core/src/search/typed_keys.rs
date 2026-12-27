//! `typed_keys`: the type of each aggregation and suggestion in front of its name, as in `lterms#hosts`. Clients that turn
//! an answer into objects of their language ask for it.

use serde_json::{Map, Value};

use super::{SearchResult, request::SearchRequest};
use crate::{
    aggs::{
        Agg, composite,
        pipeline::{Kind, Sibling},
        request::{AggKind, Sketch},
        values::Typed,
    },
    fields,
    mapping::Mappings,
};

/// How an answer names its aggregations and suggestions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    /// As the request does.
    Plain,
    /// With their types.
    Typed,
}

impl From<Option<bool>> for Names {
    /// What the parameter says, if it is there.
    fn from(typed_keys: Option<bool>) -> Self {
        if typed_keys == Some(true) {
            Self::Typed
        } else {
            Self::Plain
        }
    }
}

/// Names the types in `result`, that of `request` on indices with `mappings`, when it asks for them. Results that have
/// their types already stay as they are.
pub fn name<'a>(
    result: &mut SearchResult,
    request: &SearchRequest,
    mappings: &(impl Iterator<Item = &'a Mappings> + Clone),
) {
    if request.names == Names::Plain {
        return;
    }
    if let (Some(aggs), Some(results)) = (&request.aggs, &mut result.aggregations) {
        level(aggs, mappings, results);
    }
    if let (Some(asked), Some(results)) = (&request.suggest, &mut result.suggest) {
        for suggestion in &asked.suggestions {
            rename(results, &suggestion.name, suggestion.kind());
        }
    }
}

/// [`name`] in `body`, the answer that shows the result.
pub fn name_in<'a>(
    body: &mut Value,
    request: &SearchRequest,
    mappings: &(impl Iterator<Item = &'a Mappings> + Clone),
) {
    let mut take = |part: &str| match body.get_mut(part).map(Value::take) {
        Some(Value::Object(results)) => Some(results),
        _ => None,
    };
    let mut result = SearchResult {
        aggregations: take("aggregations"),
        suggest: take("suggest"),
        ..SearchResult::default()
    };
    name(&mut result, request, mappings);
    for (part, results) in [
        ("aggregations", result.aggregations),
        ("suggest", result.suggest),
    ] {
        if let Some(results) = results {
            body[part] = Value::Object(results);
        }
    }
}

/// Names the types of `aggs` in `results`, the aggregations of an answer or of a bucket.
fn level<'a>(
    aggs: &[Agg],
    mappings: &(impl Iterator<Item = &'a Mappings> + Clone),
    results: &mut Map<String, Value>,
) {
    for agg in aggs {
        let subs = composite::subs_of(aggs, agg);
        if let Some(Value::Object(result)) = results.get_mut(&agg.name)
            && !subs.is_empty()
        {
            match result.get_mut("buckets") {
                Some(Value::Array(buckets)) => {
                    for bucket in buckets.iter_mut().filter_map(Value::as_object_mut) {
                        level(subs, mappings, bucket);
                    }
                }
                Some(Value::Object(buckets)) => {
                    for bucket in buckets.values_mut().filter_map(Value::as_object_mut) {
                        level(subs, mappings, bucket);
                    }
                }
                _ => level(subs, mappings, result),
            }
        }
        rename(results, &agg.name, kind(agg, mappings));
    }
}

fn rename(results: &mut Map<String, Value>, name: &str, kind: &str) {
    if let Some(result) = results.remove(name) {
        results.insert(format!("{kind}#{name}"), result);
    }
}

/// The name OpenSearch has for the result of `agg`.
fn kind<'a>(agg: &Agg, mappings: &(impl Iterator<Item = &'a Mappings> + Clone)) -> &'static str {
    let values = || Values::of(agg, mappings.clone());
    match &agg.kind {
        AggKind::Percentiles {
            is_ranks, sketch, ..
        } => match (sketch, is_ranks) {
            (Sketch::Digest(_), true) => "tdigest_percentile_ranks",
            (Sketch::Digest(_), false) => "tdigest_percentiles",
            (Sketch::Hdr(_), true) => "hdr_percentile_ranks",
            (Sketch::Hdr(_), false) => "hdr_percentiles",
        },
        AggKind::Sampler(_) => "sampler",
        AggKind::Joined(joined) => joined.name(),
        AggKind::Terms { .. } => match values() {
            Values::Unmapped | Values::Text => "sterms",
            Values::Whole => "lterms",
            Values::Unsigned => "ulterms",
            Values::Fraction => "dterms",
        },
        AggKind::RareTerms(_) => match values() {
            Values::Unmapped => "sterms",
            Values::Text => "srareterms",
            _ => "lrareterms",
        },
        AggKind::Significant(_) => match values() {
            Values::Unmapped | Values::Text => "sigsterms",
            _ => "siglterms",
        },
        AggKind::Pipeline(pipeline) => match &pipeline.kind {
            Kind::Derivative { .. } => "derivative",
            Kind::Sibling(Sibling::Min | Sibling::Max) => "bucket_metric_value",
            Kind::Sibling(Sibling::Stats) => "stats_bucket",
            Kind::Sibling(Sibling::ExtendedStats { .. }) => "extended_stats_bucket",
            Kind::Sibling(Sibling::Percentiles { .. }) => "percentiles_bucket",
            _ => "simple_value",
        },
        other => other.name(),
    }
}

/// What the keys of an aggregation are on all indices together.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Values {
    Unmapped,
    Text,
    Whole,
    Unsigned,
    Fraction,
}

impl Values {
    fn of<'a>(agg: &Agg, mappings: impl Iterator<Item = &'a Mappings>) -> Self {
        let path = agg.source.field.as_deref().unwrap_or_default();
        let of = |mappings: &Mappings| {
            let field = fields::lookup(mappings, path);
            let typed = Typed::of(field, None);
            let given = agg.source.value_type.and_then(|given| {
                let kind = field.map(|_| path);
                given.on(agg, (path, kind), typed.clone()).ok()
            });
            match given.unwrap_or(typed) {
                Typed::Unmapped => Self::Unmapped,
                Typed::Integer | Typed::Bool | Typed::Date(_) => Self::Whole,
                Typed::Unsigned => Self::Unsigned,
                Typed::Double | Typed::Float => Self::Fraction,
                _ => Self::Text,
            }
        };
        mappings.map(of).max().unwrap_or(Self::Unmapped)
    }
}

#[cfg(test)]
mod tests;
