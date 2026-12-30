//! `significant_terms`: the values with the best scores over all shards.

use serde_json::Value;

use super::{Agg, Plan, listed, number, shown_key};
use crate::{
    aggs::{
        significant::{Found, Significant, heuristic::Counts},
        values::Typed,
    },
    breaker::Charge,
    error::IndexError,
};

pub(super) fn shown(
    agg: &Agg,
    plan: &Plan,
    asked: &Significant,
    found: Found,
    charge: &Charge,
) -> Result<Value, IndexError> {
    let Found {
        documents,
        background,
        buckets,
        counts,
        ..
    } = found;
    let by = asked.heuristic.scorer(&plan.scripts)?;
    let mut scored = Vec::new();
    for (key, bucket) in buckets.into_sorted() {
        let with = counts.get(&key).copied().unwrap_or_default();
        let score = by.score(&Counts {
            with: bucket.count,
            documents,
            background_with: with,
            background: background.unwrap_or_default(),
        })?;
        if bucket.count >= asked.min_doc_count && score > 0.0 {
            scored.push((score, key, bucket, with));
        }
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.truncate(asked.size);
    let measures: Vec<(f64, u64)> = scored.iter().map(|one| (one.0, one.3)).collect();
    let entries = scored.into_iter().map(|(_, key, bucket, _)| {
        let (shown, text) = shown_key(&agg.kind, plan, &key);
        (shown, text, bucket)
    });
    let mut shown = listed(agg, plan, entries, false, charge)?;
    let rows = shown["buckets"].as_array_mut();
    let rows = rows.into_iter().flatten().filter_map(Value::as_object_mut);
    for (row, (score, with)) in rows.zip(measures) {
        if plan.typed == Typed::Bool {
            row.insert("key_as_string".into(), (row["key"] == 1).into());
        }
        row.insert("score".into(), number(score));
        row.insert("bg_count".into(), with.into());
    }
    if let (Some(background), Some(shown)) = (background, shown.as_object_mut()) {
        shown.insert("doc_count".into(), documents.into());
        shown.insert("bg_count".into(), background.into());
    }
    Ok(shown)
}
