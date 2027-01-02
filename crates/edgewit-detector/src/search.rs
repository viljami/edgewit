//! What a detector searches. All searches have `size` 0: their aggregations say all.

use serde_json::{Map, Value, json};

use crate::{definition::Definition, entity::Entity, row::whole};

/// How many intervals one search has at most, as OpenSearch's setting `batch_task_piece_size`.
pub const MOST_ROWS: i64 = 1000;

/// How many entities a page has.
const PAGE: u32 = 1000;

fn body(filter: &[Value], aggregations: &Value) -> Value {
    json!({
        "size": 0,
        "track_total_hits": false,
        "query": {"bool": {"filter": filter}},
        "aggregations": aggregations,
    })
}

/// The clauses for the documents of `entity` from `start` to before `end`.
fn filter(detector: &Definition, entity: Option<&Entity>, times: Option<(i64, i64)>) -> Vec<Value> {
    let mut clauses = vec![detector.filter.clone()];
    clauses.extend(entity.iter().flat_map(|entity| entity.terms()));
    if let Some((start, end)) = times {
        let range = json!({"gte": start, "lt": end, "format": "epoch_millis"});
        clauses.push(json!({"range": {(&detector.time_field): range}}));
    }
    clauses
}

fn features(detector: &Definition) -> Map<String, Value> {
    let features = detector.enabled().into_iter();
    let named = features.map(|feature| (feature.id.clone().unwrap_or_default(), feature.query()));
    named.collect()
}

/// The oldest and the newest time of the documents.
#[must_use]
pub fn times(detector: &Definition, entity: Option<&Entity>) -> Value {
    let field = &detector.time_field;
    let aggregations =
        json!({"oldest": {"min": {"field": field}}, "newest": {"max": {"field": field}}});
    body(&filter(detector, entity, None), &aggregations)
}

/// Those two in an answer to [`times`]; `None` without a document.
#[must_use]
pub fn found_times(answer: &Value) -> Option<(i64, i64)> {
    let time = |name: &str| whole(answer["aggregations"][name]["value"].as_f64()?);
    Some((time("oldest")?, time("newest")?))
}

/// The features of each interval from `start` to before `end`, of those without documents too.
#[must_use]
pub fn rows(detector: &Definition, entity: Option<&Entity>, (start, end): (i64, i64)) -> Value {
    let every = detector.interval.millis();
    let histogram = json!({
        "field": detector.time_field,
        "fixed_interval": format!("{every}ms"),
        "offset": format!("{}ms", start.rem_euclid(every)),
        "min_doc_count": 0,
        "extended_bounds": {"min": start, "max": end - 1},
    });
    let aggregations =
        json!({"rows": {"date_histogram": histogram, "aggregations": features(detector)}});
    body(&filter(detector, entity, Some((start, end))), &aggregations)
}

/// The features of all documents: whether each says something.
#[must_use]
pub fn everything(detector: &Definition) -> Value {
    body(&filter(detector, None, None), &json!(features(detector)))
}

/// The entities that have documents from `start` to before `end`, with their features, after the one with the key
/// `after`.
#[must_use]
pub fn entities(detector: &Definition, times: (i64, i64), after: Option<&Value>) -> Value {
    let sources = detector.categories.iter();
    let sources = sources.map(|field| json!({(field): {"terms": {"field": field}}}));
    let mut composite = json!({"size": PAGE, "sources": sources.collect::<Vec<_>>()});
    if let Some(after) = after {
        composite["after"] = after.clone();
    }
    let aggregations =
        json!({"entities": {"composite": composite, "aggregations": features(detector)}});
    body(&filter(detector, None, Some(times)), &aggregations)
}

/// How many entities [`count_entities`] counts at most when they have two categories.
const COUNTED: u32 = 10_000;

/// How many entities there are in all documents.
#[must_use]
pub fn count_entities(detector: &Definition) -> Value {
    let entities = match detector.categories.as_slice() {
        [field] => json!({"cardinality": {"field": field}}),
        fields => {
            let sources = fields
                .iter()
                .map(|field| json!({(field): {"terms": {"field": field}}}));
            json!({"composite": {"size": COUNTED, "sources": sources.collect::<Vec<_>>()}})
        }
    };
    body(
        &filter(detector, None, None),
        &json!({"entities": entities}),
    )
}

/// The number in an answer to [`count_entities`].
#[must_use]
pub fn entities_counted(answer: &Value) -> u64 {
    let entities = &answer["aggregations"]["entities"];
    let buckets = entities["buckets"]
        .as_array()
        .map(|buckets| buckets.len() as u64);
    entities["value"].as_u64().or(buckets).unwrap_or_default()
}

#[cfg(test)]
mod tests;
