//! Looking for the pairs of findings, and how the API shows them.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{Value, json};

/// The most pairs that a request looks at, the last ones.
const MOST_PAIRS: usize = 10_000;

/// The search for the pairs from `start` to `end`, in milliseconds since 1970.
#[must_use]
pub fn between(start: i64, end: i64) -> Value {
    json!({
        "size": MOST_PAIRS,
        "query": {"range": {"timestamp": {"gte": start, "lte": end}}},
        "sort": [{"timestamp": "desc"}, {"finding1": "asc"}, {"finding2": "asc"}],
    })
}

/// The search for the finding `id` in logs of the type `log_type`.
#[must_use]
pub fn asked(id: &str, log_type: &str) -> Value {
    json!({
        "size": 1,
        "query": {"bool": {"filter": [
            {"term": {"id": id}},
            {"term": {"queries.tags": log_type.to_lowercase()}},
        ]}},
    })
}

/// `GET _plugins/_security_analytics/correlations`: the pairs that a search answered.
#[must_use]
pub fn listed(answer: &Value) -> Value {
    let pairs = sources(answer).map(|pair| {
        let mut shown = pair.clone();
        if let Some(fields) = shown.as_object_mut() {
            fields.remove("timestamp");
        }
        shown
    });
    json!({"findings": pairs.collect::<Value>()})
}

/// A finding whose company is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Near<'a> {
    pub finding: &'a str,
    /// When it was found, in milliseconds since 1970.
    pub at: i64,
    /// How many pairs to look at, those that are closest in time.
    pub count: usize,
}

impl Near<'_> {
    /// `GET _plugins/_security_analytics/findings/correlate`: of the pairs that a search answered, the findings that belong
    /// together with this one, also through others. The closer in time, the higher their score.
    #[must_use]
    pub fn show(&self, answer: &Value) -> Value {
        let mut pairs: Vec<Link> = sources(answer).filter_map(Link::read).collect();
        let mut known = HashSet::from([self.finding]);
        loop {
            let before = known.len();
            for pair in &pairs {
                if pair.findings.iter().any(|(id, _)| known.contains(id)) {
                    known.extend(pair.findings.iter().map(|(id, _)| id));
                }
            }
            if known.len() == before {
                break;
            }
        }
        pairs.retain(|pair| known.contains(pair.findings[0].0));
        pairs.sort_by_key(|pair| (self.seconds(pair), pair.findings));
        pairs.truncate(self.count);
        // The first pair of a finding is the closest.
        let mut shown: BTreeMap<(&str, &str), (u64, BTreeSet<&str>)> = BTreeMap::new();
        for pair in &pairs {
            let others = pair.findings.iter();
            for finding in others.filter(|(id, _)| *id != self.finding) {
                let (_, rules) = shown
                    .entry(*finding)
                    .or_insert_with(|| (self.seconds(pair), BTreeSet::new()));
                rules.extend(&pair.rules);
            }
        }
        let mut shown: Vec<_> = shown.into_iter().collect();
        shown.sort_by_key(|(_, (seconds, _))| *seconds);
        let findings = shown.into_iter().map(|((id, log_type), (seconds, rules))| {
            let seconds = f64::from(u32::try_from(seconds).unwrap_or(u32::MAX));
            let score = 1.0 / (1.0 + seconds * seconds);
            json!({"finding": id, "detector_type": log_type, "score": score, "rules": rules})
        });
        json!({"findings": findings.collect::<Value>()})
    }

    /// How many whole seconds `pair` is away.
    fn seconds(&self, pair: &Link) -> u64 {
        pair.at.abs_diff(self.at) / 1000
    }
}

/// A pair that is kept.
struct Link<'a> {
    /// The ids of the findings, and the types of their logs.
    findings: [(&'a str, &'a str); 2],
    rules: Vec<&'a str>,
    at: i64,
}

impl<'a> Link<'a> {
    fn read(kept: &'a Value) -> Option<Self> {
        let finding =
            |id: &str, log_type: &str| Some((kept[id].as_str()?, kept[log_type].as_str()?));
        let rules = kept["rules"].as_array()?.iter();
        Some(Self {
            findings: [
                finding("finding1", "logType1")?,
                finding("finding2", "logType2")?,
            ],
            rules: rules.filter_map(Value::as_str).collect(),
            at: kept["timestamp"].as_i64()?,
        })
    }
}

/// The documents that a search answered.
fn sources(answer: &Value) -> impl Iterator<Item = &Value> {
    let hits = answer["hits"]["hits"].as_array().into_iter().flatten();
    hits.map(|hit| &hit["_source"])
}

#[cfg(test)]
mod tests;
