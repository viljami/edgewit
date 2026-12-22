//! The buckets of a `range` aggregation as OpenSearch's response shows them.

use serde_json::{Map, Value, json};

use super::{
    super::{request::RangeSpec, zone::Zone},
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
        None => plan.typed.text(x),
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
    let mut list = Vec::new();
    let mut by_key = Map::new();
    for (from, to, key, bucket) in entries {
        if stop::shown() {
            break;
        }
        let text = |x: Option<f64>| x.map(|x| shown(x).unwrap_or_else(|| java_double(x)));
        let key = key.unwrap_or_else(|| {
            format!(
                "{}-{}",
                text(from).unwrap_or_else(|| "*".into()),
                text(to).unwrap_or_else(|| "*".into())
            )
        });
        let mut out = Map::new();
        if !keyed {
            out.insert("key".into(), key.clone().into());
        }
        for (name, x) in [("from", from), ("to", to)] {
            if let Some(x) = x {
                out.insert(name.into(), number(x));
                if let Some(text) = shown(x) {
                    out.insert(format!("{name}_as_string"), text.into());
                }
            }
        }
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
