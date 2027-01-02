//! What suits the documents that a detector or a forecaster is to watch: how long its intervals should be at least, and
//! whether enough of them have documents. OpenSearch's plugin looks for it in the same steps: the time between documents
//! ([`zoom`]), then longer intervals until enough in a row have some ([`enough`]).

pub mod zoom;

use serde_json::{Value, json};

use crate::{
    definition::{Definition, FEWEST_ROWS},
    entity::Entity,
    period::Period,
    row::whole,
};

/// How many entities are looked at to find the one in the middle.
const ENTITIES: u32 = 1000;

/// The lengths to try, in minutes.
const LADDER: [i64; 15] = [
    1, 2, 5, 10, 15, 30, 60, 120, 240, 480, 720, 1440, 2880, 10_080, 43_200,
];

/// How many lengths are tried at most.
pub const MOST_TRIES: usize = 10;

pub const MINUTE: i64 = 60_000;

/// The length to try after `minutes`, if any is longer.
#[must_use]
pub fn longer(minutes: i64) -> Option<i64> {
    let next = LADDER.into_iter().find(|step| *step > minutes);
    let doubled = || u64::try_from(minutes).ok()?.checked_next_power_of_two();
    next.or_else(|| i64::try_from(doubled()?).ok())
        .filter(|next| *next > minutes)
}

/// `millis` in minutes, rounded up.
#[must_use]
pub const fn minutes_up(millis: i64) -> i64 {
    millis.div_euclid(MINUTE) + (millis.rem_euclid(MINUTE) > 0) as i64
}

/// Which documents a histogram counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of<'a> {
    /// All of them.
    All,
    /// Those that the filter finds, of this entity if there is one.
    Filtered(Option<&'a Entity>),
}

impl Of<'_> {
    fn clauses(self, detector: &Definition) -> Vec<Value> {
        match self {
            Self::All => Vec::new(),
            Self::Filtered(entity) => {
                let mut clauses = vec![detector.filter.clone()];
                clauses.extend(entity.iter().flat_map(|entity| entity.terms()));
                clauses
            }
        }
    }
}

fn body(filter: &[Value], aggregations: &Value) -> Value {
    json!({
        "size": 0,
        "track_total_hits": false,
        "query": {"bool": {"filter": filter}},
        "aggregations": aggregations,
    })
}

/// The newest time of all documents, which [`crate::search::found_times`] reads.
#[must_use]
pub fn newest(detector: &Definition) -> Value {
    let field = &detector.time_field;
    body(
        &[],
        &json!({"oldest": {"min": {"field": field}}, "newest": {"max": {"field": field}}}),
    )
}

/// The documents in intervals of `every` milliseconds, as many as it learns from, that end with the one of `newest`.
#[must_use]
pub fn counts(detector: &Definition, of: Of, every: i64, newest: i64) -> Value {
    let span = i64::try_from(detector.history).unwrap_or(i64::MAX);
    let start = newest.saturating_sub(span.saturating_mul(every));
    let mut filter = of.clauses(detector);
    let range = json!({"gte": start, "lt": newest, "format": "epoch_millis"});
    filter.push(json!({"range": {(&detector.time_field): range}}));
    let histogram = json!({
        "field": detector.time_field,
        "fixed_interval": format!("{every}ms"),
        "offset": format!("{}ms", start.rem_euclid(every)),
        "min_doc_count": 1,
    });
    body(&filter, &json!({"rows": {"date_histogram": histogram}}))
}

/// Whether an answer to [`counts`] has enough rows in a row with documents to learn from.
#[must_use]
pub fn enough(detector: &Definition, answer: &Value, every: i64) -> bool {
    let buckets = answer["aggregations"]["rows"]["buckets"].as_array();
    let starts = buckets
        .into_iter()
        .flatten()
        .filter_map(|bucket| bucket["key"].as_i64());
    let (mut together, mut last, mut found) = (0, None, 0);
    for start in starts {
        let follows = last.is_some_and(|last| start - last == every);
        together = if follows { together + 1 } else { 1 };
        found += usize::from(together >= detector.shingles);
        last = Some(start);
    }
    found >= FEWEST_ROWS
}

/// The entities with documents before `newest`, of which [`middle_of`] takes one.
#[must_use]
pub fn entities(detector: &Definition, newest: i64) -> Value {
    let every = detector.interval.millis().max(60 * MINUTE);
    let span = i64::try_from(detector.history).unwrap_or(i64::MAX);
    let start = newest.saturating_sub(span.saturating_mul(every));
    let range = json!({"gte": start, "lte": newest, "format": "epoch_millis"});
    let entities = match detector.categories.as_slice() {
        [field] => json!({"terms": {"field": field, "order": {"_count": "asc"}}}),
        fields => {
            let sources = fields
                .iter()
                .map(|field| json!({(field): {"terms": {"field": field}}}));
            json!({"composite": {"size": ENTITIES, "sources": sources.collect::<Vec<_>>()}})
        }
    };
    body(
        &[json!({"range": {(&detector.time_field): range}})],
        &json!({"entities": entities}),
    )
}

/// The entity with a middling number of documents in an answer to [`entities`].
#[must_use]
pub fn middle_of(detector: &Definition, answer: &Value) -> Option<Entity> {
    let buckets = answer["aggregations"]["entities"]["buckets"].as_array()?;
    let mut buckets: Vec<&Value> = buckets.iter().collect();
    buckets.sort_by_key(|bucket| bucket["doc_count"].as_u64());
    let middle = buckets.get(buckets.len().checked_sub(1)? / 2)?;
    let key = &middle["key"];
    Some(match detector.categories.as_slice() {
        [field] => {
            let key = middle.get("key_as_string").unwrap_or(key);
            Entity::of_key(&detector.categories, &json!({(field): key}))
        }
        fields => Entity::of_key(fields, key),
    })
}

/// How long to wait for documents when the newest is from `newest`: one interval more than it is ago.
#[must_use]
pub fn delay(detector: &Definition, newest: i64, now: i64) -> Period {
    let every = detector.interval.millis().max(1);
    let behind = (now - newest).max(0);
    let waits = if behind == 0 {
        0
    } else {
        (behind + every - 1) / every + 1
    };
    Period::minutes(minutes_up(waits * every))
}

/// How many rows to learn from when there are documents from `oldest` to `newest`, and intervals of so many `minutes`.
#[must_use]
pub fn history(detector: &Definition, (oldest, newest): (i64, i64), minutes: i64) -> usize {
    const MOST: i64 = 10_000;
    let rows = (newest - oldest).max(0) / (minutes.max(1) * MINUTE);
    let rows = usize::try_from(rows.min(MOST)).unwrap_or_default();
    rows.max(detector.usual_history())
}

/// The time in an aggregation with one value.
fn time(aggregation: &Value) -> Option<i64> {
    whole(aggregation["value"].as_f64()?)
}

#[cfg(test)]
mod tests;
