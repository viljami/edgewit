//! The buckets of a `range` aggregation as OpenSearch's response shows them.

use serde_json::{Map, Value, json};

use super::{
    super::{request::RangeSpec, values::Typed, zone::Zone},
    Agg, Bucket, Plan, java_double, number, render,
};
use crate::{
    breaker::{self, Charge},
    error::IndexError,
    stop,
};

/// A `range` bucket with its bounds and its own key, if the request named one.
type RangeEntry = (Option<f64>, Option<f64>, Option<String>, Bucket);

/// The buckets of a `range` aggregation, in the order of their bounds.
pub(super) fn range(
    agg: &Agg,
    plan: &Plan,
    specs: &[RangeSpec],
    buckets: Vec<Bucket>,
    keyed: bool,
    zone: Option<&Zone>,
    charge: &Charge,
) -> Result<Value, IndexError> {
    let shown = |x: f64| match zone {
        Some(zone) => plan.typed.text_in(x, zone),
        None => plan.text(x),
    };
    let mut entries: Vec<RangeEntry> = plan
        .ranges
        .iter()
        .zip(specs)
        .zip(buckets)
        .map(|(((from, to), spec), bucket)| (*from, *to, spec.key.clone(), bucket))
        .collect();
    let bound = |x: Option<f64>, none: f64| x.unwrap_or(none);
    entries.sort_by(|a, b| {
        bound(a.0, f64::NEG_INFINITY)
            .total_cmp(&bound(b.0, f64::NEG_INFINITY))
            .then(bound(a.1, f64::INFINITY).total_cmp(&bound(b.1, f64::INFINITY)))
    });
    let rows = entries.into_iter().map(|(from, to, key, bucket)| {
        let text = |x: Option<f64>| {
            x.map_or_else(
                || "*".into(),
                |x| shown(x).unwrap_or_else(|| java_double(x)),
            )
        };
        let key = key.unwrap_or_else(|| format!("{}-{}", text(from), text(to)));
        let mut bounds = Map::new();
        for (name, x) in [("from", from), ("to", to)] {
            if let Some(x) = x {
                bounds.insert(name.into(), number(x));
                let text = match zone {
                    Some(_) => shown(x).map(Value::String),
                    None => super::metrics::text(plan, x, plan.typed == Typed::Unsigned),
                };
                if let Some(text) = text {
                    bounds.insert(format!("{name}_as_string"), text);
                }
            }
        }
        ((key, bounds), bucket)
    });
    listed(agg, plan, rows, keyed, charge)
}

/// The buckets of `rows`, each with its key and its bounds as they show.
pub(super) fn listed(
    agg: &Agg,
    plan: &Plan,
    rows: impl Iterator<Item = ((String, Map<String, Value>), Bucket)>,
    keyed: bool,
    charge: &Charge,
) -> Result<Value, IndexError> {
    let mut list = Vec::new();
    let mut by_key = Map::new();
    for ((key, bounds), bucket) in rows {
        if stop::shown() {
            break;
        }
        let mut out = Map::new();
        if !keyed {
            out.insert("key".into(), key.clone().into());
        }
        out.extend(bounds);
        out.insert("doc_count".into(), bucket.count.into());
        out.extend(render(&agg.subs, &plan.subs, bucket.subs, charge)?);
        breaker::grew(breaker::bucket(&out));
        charge.check(&agg.name)?;
        if keyed {
            by_key.insert(key, Value::Object(out));
        } else {
            list.push(Value::Object(out));
        }
    }
    Ok(if keyed {
        json!({"buckets": by_key})
    } else {
        json!({"buckets": list})
    })
}
