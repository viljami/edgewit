//! Which findings a rule puts together. Every finding that is close enough in time is a candidate, and the documents that
//! the queries of the rule find decide.

use std::collections::{BTreeSet, HashMap};

use serde_json::{Value, json};

use super::{Query, Rule};

/// The most findings that a rule looks at in one run, the last ones, and so the most documents of a query.
pub const MOST_FOUND: usize = 1000;

/// The most findings that a rule puts together with a new one, those that are closest in time.
const MOST_PAIRS: usize = 100;

/// Where a document is: its index and its id.
pub type Place = (String, String);

/// A finding of a detector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    /// The type of the logs of its detector.
    pub log_type: String,
    /// When it was found, in milliseconds since 1970.
    pub at: i64,
    pub place: Place,
}

impl Found {
    /// The finding that is kept as `body`; `None` when it is none of a detector.
    #[must_use]
    pub fn read(body: &Value) -> Option<Self> {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        Some(Self {
            id: text(&body["id"])?,
            // Behind the level of the rule.
            log_type: text(&body["queries"][0]["tags"][1])?,
            at: body["timestamp"].as_i64()?,
            place: (text(&body["index"])?, text(&body["related_doc_ids"][0])?),
        })
    }
}

/// A query of a rule and the documents that it found, each with the values of its field.
#[derive(Debug)]
pub struct Side<'a> {
    query: &'a Query,
    documents: HashMap<Place, Vec<String>>,
}

impl<'a> Side<'a> {
    /// What the search of `query` answered.
    #[must_use]
    pub fn read(query: &'a Query, answer: &Value) -> Self {
        let hits = answer["hits"]["hits"].as_array().into_iter().flatten();
        let text = |value: &Value| {
            value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned)
        };
        let documents = hits.map(|hit| {
            let values = query.field.iter();
            let values = values.filter_map(|field| hit["fields"][field].as_array());
            let place = (text(&hit["_index"]), text(&hit["_id"]));
            (place, values.flatten().map(text).collect())
        });
        Self {
            query,
            documents: documents.collect(),
        }
    }

    /// The values of the document of `found`, when the query is about it.
    fn values(&self, found: &Found) -> Option<&[String]> {
        let is_ours = self.query.category == found.log_type;
        let values = self.documents.get(&found.place).filter(|_| is_ours)?;
        Some(values)
    }
}

/// Two findings that belong together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    /// The later one, and the one before.
    pub findings: [Found; 2],
    /// The ids of the rules that say so.
    pub rules: BTreeSet<String>,
}

impl Pair {
    fn new(one: &Found, other: &Found, rule: &str) -> Self {
        let mut findings = [one.clone(), other.clone()];
        findings.sort_by(|one, other| (other.at, &other.id).cmp(&(one.at, &one.id)));
        Self {
            findings,
            rules: BTreeSet::from([rule.to_owned()]),
        }
    }

    /// The same for the same findings, whichever was looked at first.
    #[must_use]
    pub fn id(&self) -> String {
        let [later, before] = &self.findings;
        format!("{}:{}", later.id, before.id)
    }

    /// As it is kept.
    #[must_use]
    pub fn render(&self) -> Value {
        let [later, before] = &self.findings;
        json!({
            "finding1": later.id,
            "logType1": later.log_type,
            "finding2": before.id,
            "logType2": before.log_type,
            "rules": self.rules,
            "timestamp": later.at,
        })
    }
}

/// The search for the findings that `rule` may put together with those that are `new`, which it finds too; `None` when the
/// rule is about none of them.
#[must_use]
pub fn candidates(rule: &Rule, new: &[Found]) -> Option<Value> {
    let types: BTreeSet<&str> = rule
        .queries
        .iter()
        .map(|query| query.category.as_str())
        .collect();
    let ours = new
        .iter()
        .filter(|found| types.contains(found.log_type.as_str()));
    let times: BTreeSet<i64> = ours.map(|found| found.at).collect();
    let (first, last) = (times.first()?, times.last()?);
    let near = json!({
        "gte": first.saturating_sub(rule.window),
        "lte": last.saturating_add(rule.window),
    });
    Some(json!({
        "size": MOST_FOUND,
        "query": {"bool": {"filter": [
            {"terms": {"queries.tags": types}},
            {"range": {"timestamp": near}},
        ]}},
        "sort": [{"timestamp": "desc"}],
        "track_total_hits": false,
    }))
}

/// The pairs that `rule`, with its id, makes of those of the `candidates` that are `new` and any others. `sides` are its
/// queries with what they found.
#[must_use]
pub fn pairs(
    (id, rule): (&str, &Rule),
    candidates: &[Found],
    is_new: impl Fn(&str) -> bool,
    sides: &[Side],
) -> Vec<Pair> {
    // Each candidate with the values that the queries see in its document; `None` is a query without a field.
    let seen = candidates.iter().map(|found| {
        let values = sides.iter().filter_map(|side| {
            let values = side.values(found)?;
            Some(side.query.field.as_ref().map(|_| values))
        });
        (found, values.collect())
    });
    let seen: Vec<(&Found, Vec<Option<&[String]>>)> = seen.collect();
    let mut pairs = Vec::new();
    for (one, ours) in seen.iter().filter(|(found, _)| is_new(&found.id)) {
        let others = seen.iter().filter(|(other, theirs)| {
            other.id != one.id
                && apart(one, other) <= rule.window
                && ours
                    .iter()
                    .any(|ours| theirs.iter().any(|theirs| share(*ours, *theirs)))
        });
        let mut others: Vec<&Found> = others.map(|(other, _)| *other).collect();
        others.sort_by_key(|other| (apart(one, other), &other.id));
        others.truncate(MOST_PAIRS);
        pairs.extend(others.into_iter().map(|other| Pair::new(one, other, id)));
    }
    pairs
}

/// How many milliseconds are between two findings.
fn apart(one: &Found, other: &Found) -> i64 {
    one.at.saturating_sub(other.at).saturating_abs()
}

/// Whether two documents share a value. One that no field was asked of goes with all.
fn share(ours: Option<&[String]>, theirs: Option<&[String]>) -> bool {
    match (ours, theirs) {
        (Some(ours), Some(theirs)) => ours.iter().any(|value| theirs.contains(value)),
        _ => true,
    }
}

#[cfg(test)]
mod tests;
