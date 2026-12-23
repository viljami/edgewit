//! `rare_terms`, `geohash_grid`, `geotile_grid` and `adjacency_matrix`: buckets that show in one order, only those with
//! documents.

use serde_json::Value;

use super::{Agg, AggKind, Bucket, Key, Order, Plan, listed, shown_key, sorted};
use crate::{breaker::Charge, error::IndexError};

pub(super) fn shown(
    agg: &Agg,
    plan: &Plan,
    mut buckets: Vec<(Key, Bucket)>,
    charge: &Charge,
) -> Result<Value, IndexError> {
    buckets.retain(|(_, bucket)| bucket.count > 0);
    match &agg.kind {
        // The rarest first.
        AggKind::RareTerms(rare) => {
            buckets.retain(|(_, bucket)| bucket.count <= rare.max_doc_count);
            buckets = sorted(agg, &[Order::Count { ascending: true }], buckets);
        }
        // The cell with the most places first, and of two with as many the one with the larger number.
        AggKind::Grid(cells) => {
            let order = [
                Order::Count { ascending: false },
                Order::Key { ascending: false },
            ];
            buckets = sorted(agg, &order, buckets);
            buckets.truncate(cells.size);
        }
        _ => {}
    }
    let entries = buckets.into_iter().map(|(key, bucket)| {
        let (shown, text) = shown_key(&agg.kind, plan, &key);
        (shown, text, bucket)
    });
    listed(agg, plan, entries, false, charge)
}
