//! The shape of aggregations: their types, sorted, and below each its own.

use serde_json::{Map, Value};

use super::Fields;

/// The aggregations of other aggregations, which a shape lists last.
const PIPELINES: [&str; 15] = [
    "avg_bucket",
    "bucket_script",
    "bucket_selector",
    "bucket_sort",
    "cumulative_sum",
    "derivative",
    "extended_stats_bucket",
    "max_bucket",
    "min_bucket",
    "moving_avg",
    "moving_fn",
    "percentiles_bucket",
    "serial_diff",
    "stats_bucket",
    "sum_bucket",
];

/// The aggregations of `body`, under either name.
pub(super) fn within(body: &Value) -> Option<&Map<String, Value>> {
    let found = body.get("aggs").or_else(|| body.get("aggregations"));
    found.and_then(Value::as_object)
}

/// The type of the aggregation `body`, and what it is given.
fn typed(body: &Value) -> Option<(&str, &Value)> {
    let mut parts = body.as_object()?.iter();
    let (kind, given) =
        parts.find(|(key, _)| !matches!(key.as_str(), "aggs" | "aggregations" | "meta"))?;
    Some((kind, given))
}

/// Adds `aggs` to a shape, so many spaces in.
pub(super) fn write(
    aggs: &Map<String, Value>,
    indent: usize,
    fields: Fields<'_>,
    out: &mut String,
) {
    let spaces = " ".repeat(indent);
    let typed = aggs
        .values()
        .filter_map(|body| Some((typed(body)?, within(body))));
    let (pipelines, others): (Vec<_>, Vec<_>) =
        typed.partition(|((kind, _), _)| PIPELINES.contains(kind));
    let mut shapes: Vec<String> = others
        .into_iter()
        .map(|((kind, given), below)| {
            let mut shape = format!("{spaces}  {kind}");
            // OpenSearch's shapes leave out the field of this one.
            let field = given.get("field").filter(|_| kind != "significant_text");
            fields.write(field.and_then(Value::as_str), &mut shape);
            shape.push('\n');
            if let Some(below) = below {
                write(below, indent + 4, fields, &mut shape);
            }
            shape
        })
        .collect();
    if !shapes.is_empty() {
        out.push_str(&spaces);
        out.push_str("aggregation:\n");
    }
    shapes.sort();
    out.extend(shapes);
    if pipelines.is_empty() {
        return;
    }
    out.push_str(&spaces);
    out.push_str("  pipeline aggregation:\n");
    let mut kinds: Vec<&str> = pipelines.iter().map(|((kind, _), _)| *kind).collect();
    kinds.sort_unstable();
    for kind in kinds {
        out.push_str(&spaces);
        out.push_str("    ");
        out.push_str(kind);
        out.push('\n');
    }
}
