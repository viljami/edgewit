//! How often the searches of this node aggregated, for `GET /_nodes/usage`: by the aggregation and by the kind of values
//! it read, once for each shard, as OpenSearch counts them.

use std::{collections::BTreeMap, sync::Mutex};

use serde_json::Value;

use super::{
    distinct,
    plan::Plan,
    request::{Agg, AggKind, Metric},
    values::Typed,
    weights,
};

type Counts = BTreeMap<&'static str, BTreeMap<&'static str, u64>>;

/// The counts since the node started.
static COUNTS: Mutex<Counts> = Mutex::new(Counts::new());

/// Counts `aggs` of a shard on which they mean `plans`.
pub(crate) fn count(aggs: &[Agg], plans: &[Plan]) {
    if aggs.is_empty() {
        return;
    }
    if let Ok(mut counts) = COUNTS.lock() {
        add(&mut counts, aggs, plans);
    }
}

/// The counts, by aggregation and kind of values.
#[must_use]
pub fn shown() -> Value {
    COUNTS
        .lock()
        .map_or(Value::Null, |counts| serde_json::json!(*counts))
}

fn add(counts: &mut Counts, aggs: &[Agg], plans: &[Plan]) {
    for (agg, plan) in aggs.iter().zip(plans) {
        let is_hidden = agg.is_internal()
            || [weights::HIDDEN, distinct::SKETCH]
                .iter()
                .any(|hidden| agg.name.starts_with(hidden));
        if !is_hidden && !matches!(agg.kind, AggKind::Pipeline(_)) {
            let of = counts.entry(agg.kind.name()).or_default();
            *of.entry(values(&agg.kind, &plan.typed)).or_default() += 1;
        }
        // Those of a `weighted_avg` or `matrix_stats` are its own parts: neither takes any from a request.
        if !matches!(agg.kind, AggKind::WeightedAvg(_) | AggKind::Matrix(_)) {
            add(counts, &agg.subs, &plan.subs);
        }
    }
}

/// The kind of the values that `kind` reads of a field of `typed`.
fn values(kind: &AggKind, typed: &Typed) -> &'static str {
    let has_no_field = match kind {
        AggKind::Significant(_) => kind.name() == "significant_text",
        AggKind::Sampler(sampler) => sampler.each.is_none(),
        _ => matches!(
            kind,
            AggKind::Filter(_)
                | AggKind::Filters(_)
                | AggKind::Global
                | AggKind::Nested(_)
                | AggKind::ReverseNested(_)
                | AggKind::Joined(_)
                | AggKind::Composite(_)
                | AggKind::Adjacency(_)
                | AggKind::Matrix(_)
                | AggKind::TopHits(_)
        ),
    };
    if has_no_field {
        return "other";
    }
    match typed {
        Typed::Bool => "boolean",
        Typed::Date(_) => "date",
        Typed::GeoPoint => "geopoint",
        Typed::Shape | Typed::Pieces => "geo_shape",
        Typed::Ip => "ip",
        Typed::Range => "range",
        Typed::Keyword | Typed::Sketch => "bytes",
        Typed::Unmapped => without_mapping(kind),
        _ => "numeric",
    }
}

/// The kind of values that `kind` usually reads, which counts for a field without a mapping.
fn without_mapping(kind: &AggKind) -> &'static str {
    match kind {
        AggKind::DateHistogram { .. }
        | AggKind::AutoDates(_)
        | AggKind::Range { dates: Some(_), .. } => "date",
        AggKind::IpRange(_) => "ip",
        AggKind::GeoCentroid
        | AggKind::GeoBounds { .. }
        | AggKind::GeoDistance(_)
        | AggKind::Grid(_) => "geopoint",
        AggKind::Terms { .. }
        | AggKind::RareTerms(_)
        | AggKind::Missing
        | AggKind::Cardinality { .. }
        | AggKind::Metric(Metric::ValueCount)
        | AggKind::Significant(_)
        | AggKind::Sampler(_) => "bytes",
        _ => "numeric",
    }
}

#[cfg(test)]
mod tests;
