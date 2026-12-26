//! What a continuous transform does with new documents: it finds the buckets that they are in, and makes those anew.

use std::collections::{BTreeSet, HashSet};

use serde_json::{Value, json};

use crate::definition::Definition;

/// The most clauses that a query of buckets has, as in OpenSearch.
const CLAUSES: usize = 1024;

/// How many buckets are looked at together.
#[must_use]
pub fn page_size(transform: &Definition) -> u32 {
    let most = CLAUSES / (transform.groups.len() + 1);
    transform
        .page_size
        .min(u32::try_from(most).unwrap_or(u32::MAX))
        .max(1)
}

/// The query for the documents of the transform that were written after `after` and up to `until`, by `_seq_no`.
#[must_use]
pub fn written(transform: &Definition, after: Option<i64>, until: i64) -> Value {
    let mut range = json!({"lte": until});
    if let Some(after) = after {
        range["gt"] = json!(after);
    }
    json!({"bool": {"must": [transform.query], "filter": [{"range": {"_seq_no": range}}]}})
}

/// The query for all documents in the buckets `keys`. It may find some of the buckets beside them, too. `dates` are the
/// target fields of the groups whose keys are times.
#[must_use]
pub fn in_buckets(transform: &Definition, keys: &[Value], dates: &BTreeSet<String>) -> Value {
    let buckets: Vec<Value> = keys
        .iter()
        .map(|key| {
            let (mut filter, mut must_not) = (Vec::new(), Vec::new());
            for group in &transform.groups {
                let is_date = dates.contains(&group.target);
                match group.query(&key[&group.target], is_date) {
                    ("must_not", clause) => must_not.push(clause),
                    (_, clause) => filter.push(clause),
                }
            }
            json!({"bool": {"filter": filter, "must_not": must_not}})
        })
        .collect();
    json!({"bool": {
        "must": [transform.query], "should": buckets, "minimum_should_match": 1,
    }})
}

/// The buckets that a run has made anew, so that it does not do so again for another shard.
#[derive(Debug, Default)]
pub struct Made(HashSet<String>);

impl Made {
    /// The keys of those `buckets` that were not made yet; now they are.
    pub fn take_new(&mut self, buckets: Vec<Value>) -> Vec<Value> {
        let keys = buckets.into_iter().map(|mut bucket| bucket["key"].take());
        keys.filter(|key| self.0.insert(key.to_string())).collect()
    }
}

#[cfg(test)]
mod tests;
