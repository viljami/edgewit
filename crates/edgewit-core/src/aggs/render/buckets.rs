//! The buckets of `filters`, and the one of an aggregation that has a single one, as OpenSearch's response shows them.

use serde_json::{Map, Value};

use super::{super::filters::Filters, Agg, Bucket, Plan, render};
use crate::{
    breaker::{self, Charge},
    error::IndexError,
};

/// A bucket without a key: its documents and the aggregations inside.
pub(super) fn bucket(
    agg: &Agg,
    plan: &Plan,
    bucket: Bucket,
    charge: &Charge,
) -> Result<Value, IndexError> {
    let mut out = Map::new();
    out.insert("doc_count".into(), bucket.count.into());
    out.extend(render(&agg.subs, &plan.subs, bucket.subs, charge)?);
    breaker::grew(breaker::bucket(&out));
    charge.check(&agg.name)?;
    Ok(Value::Object(out))
}

/// The buckets of a `filters`, by name or in order.
pub(super) fn filters(
    agg: &Agg,
    plan: &Plan,
    filters: &Filters,
    buckets: Vec<Bucket>,
    charge: &Charge,
) -> Result<Value, IndexError> {
    let shown = buckets
        .into_iter()
        .map(|one| bucket(agg, plan, one, charge))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(filters.shown(shown.into_iter()))
}
