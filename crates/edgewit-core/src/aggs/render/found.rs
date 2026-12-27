//! `rare_terms`, `geohash_grid`, `geotile_grid` and `adjacency_matrix`: buckets that show in one order, only those with
//! documents; and `auto_date_histogram` and `variable_width_histogram`, whose buckets come out as the values do.

use serde_json::{Map, Value, json};

use super::{
    super::{
        auto_dates::{AutoDates, Found, reduce},
        varied::{self, Clusters, Varied},
    },
    Agg, AggKind, Bucket, Key, Order, Plan, first, listed, number, render, shown_key,
};
use crate::{
    breaker::{self, Charge},
    error::IndexError,
    stop,
};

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
            buckets = first(
                agg,
                &[Order::Count { ascending: true }],
                buckets,
                usize::MAX,
            );
        }
        // The cell with the most places first, and of two with as many the one with the larger number.
        AggKind::Grid(cells) if !cells.is_source => {
            let order = [
                Order::Count { ascending: false },
                Order::Key { ascending: false },
            ];
            buckets = first(agg, &order, buckets, cells.size);
        }
        _ => {}
    }
    let entries = buckets.into_iter().map(|(key, bucket)| {
        let (shown, text) = shown_key(&agg.kind, plan, &key);
        (shown, text, bucket)
    });
    listed(agg, plan, entries, false, charge)
}

/// An `auto_date_histogram`: its buckets, and how long each is.
pub(super) fn auto_dates(
    agg: &Agg,
    plan: &Plan,
    asked: &AutoDates,
    found: Found,
    charge: &Charge,
) -> Result<Value, IndexError> {
    let (buckets, length) = reduce::shown(agg, asked, found)?;
    let entries = buckets.into_iter().map(|(start, bucket)| {
        let (shown, text) = shown_key(&agg.kind, plan, &Key::Long(start));
        (shown, text, bucket)
    });
    let mut shown = listed(agg, plan, entries, false, charge)?;
    shown["interval"] = length.into();
    Ok(shown)
}

/// A `variable_width_histogram`: each bucket with its least number, the average and the greatest one.
pub(super) fn varied(
    agg: &Agg,
    plan: &Plan,
    asked: &Varied,
    found: Clusters,
    charge: &Charge,
) -> Result<Value, IndexError> {
    let mut list = Vec::new();
    for one in varied::reduce::shown(agg, asked, found) {
        if stop::shown() {
            break;
        }
        let mut out = Map::new();
        for (name, x) in [("min", one.min), ("key", one.key), ("max", one.max)] {
            out.insert(name.into(), number(x));
            if let Some(text) = super::metrics::text(plan, x, name != "key") {
                out.insert(format!("{name}_as_string"), text);
            }
        }
        out.insert("doc_count".into(), one.bucket.count.into());
        out.extend(render(&agg.subs, &plan.subs, one.bucket.subs, charge)?);
        breaker::grew(breaker::bucket(&out));
        charge.check(&agg.name)?;
        list.push(Value::Object(out));
    }
    Ok(json!({"buckets": list}))
}
