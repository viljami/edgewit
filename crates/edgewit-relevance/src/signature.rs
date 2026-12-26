//! What an experiment used, as three hashes: whoever looks at its results later can ask whether a query set, a judgment
//! or a search configuration has changed since.

use std::{collections::BTreeMap, fmt::Write as _};

use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

/// The hashes by what they are of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    queries: String,
    judgments: String,
    configurations: String,
}

const QUERIES: &str = "query_set";
const JUDGMENTS: &str = "judgment_list";
const CONFIGURATIONS: &str = "search_configurations";

/// The JSON of `value` with the fields of every object in the order of their names, hashed.
fn hash(value: &Value) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(sorted(value).to_string()) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(fields) => {
            let fields: BTreeMap<&String, &Value> = fields.iter().collect();
            let fields = fields.into_iter();
            Value::Object(
                fields
                    .map(|(name, value)| (name.clone(), sorted(value)))
                    .collect(),
            )
        }
        Value::Array(values) => values.iter().map(sorted).collect(),
        other => other.clone(),
    }
}

/// The ratings of a judgment, whatever order they were kept in.
fn rows(judgment: &Value) -> Value {
    let judged = judgment["judgmentRatings"].as_array().into_iter().flatten();
    let mut rows: Vec<(String, Value)> = judged
        .map(|judged| {
            let ratings = judged["ratings"].as_array().into_iter().flatten();
            let mut ratings: Vec<Value> = ratings.map(sorted).collect();
            ratings.sort_by_cached_key(Value::to_string);
            let query = judged["query"].as_str().unwrap_or_default().to_owned();
            let row = json!({"query": query, "ratings": ratings});
            (query, row)
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows.into_iter().map(|(_, row)| row).collect()
}

/// A search without what does not change which documents are found, nor in which order.
fn search(query: &str) -> String {
    let query = query.trim();
    let Ok(mut search) = serde_json::from_str::<Map<String, Value>>(query) else {
        return query.to_owned();
    };
    search.retain(|name, _| !["from", "profile", "size"].contains(&name.as_str()));
    sorted(&Value::Object(search)).to_string()
}

impl Signature {
    /// The signature of the documents of a query set, of search configurations and of judgments, in the order that the
    /// experiment names them.
    #[must_use]
    pub fn of(set: &Value, configurations: &[Value], judgments: &[Value]) -> Self {
        let queries = set["querySetQueries"].as_array().into_iter().flatten();
        let mut queries: Vec<&str> = queries
            .filter_map(|query| query["queryText"].as_str())
            .collect();
        queries.sort_unstable();
        let judgments = judgments
            .iter()
            .map(|judgment| json!({"rows": rows(judgment)}));
        let configurations = configurations.iter().map(|configuration| {
            json!({
                "index": configuration["index"],
                "pipeline": configuration["searchPipeline"].as_str().unwrap_or_default(),
                "query": search(configuration["query"].as_str().unwrap_or_default()),
            })
        });
        Self {
            queries: hash(&json!({"queries": queries})),
            judgments: hash(&judgments.collect()),
            configurations: hash(&configurations.collect()),
        }
    }

    /// The signature that the document of an experiment has, if it has one.
    #[must_use]
    pub fn stored(experiment: &Value) -> Option<Self> {
        let stored = |name: &str| Some(experiment["inputSignature"][name].as_str()?.to_owned());
        Some(Self {
            queries: stored(QUERIES)?,
            judgments: stored(JUDGMENTS)?,
            configurations: stored(CONFIGURATIONS)?,
        })
    }

    /// The signature as the document of an experiment has it.
    #[must_use]
    pub fn shown(&self) -> Value {
        json!({
            QUERIES: self.queries, JUDGMENTS: self.judgments, CONFIGURATIONS: self.configurations
        })
    }

    /// Whether `now`, the signature of the same things today, is still this one, as OpenSearch says it.
    #[must_use]
    pub fn compared(&self, now: &Self) -> Value {
        let parts = [
            (QUERIES, self.queries != now.queries),
            (JUDGMENTS, self.judgments != now.judgments),
            (CONFIGURATIONS, self.configurations != now.configurations),
        ];
        let changed: Vec<&str> = parts
            .into_iter()
            .filter_map(|(name, has_changed)| has_changed.then_some(name))
            .collect();
        let message = match changed.as_slice() {
            [] => {
                let message = "Experiment inputs match the stored execution fingerprint.";
                return json!({"status": "VALID", "drifted_inputs": [], "message": message});
            }
            [QUERIES] => "QuerySet has changed since execution.",
            [JUDGMENTS] => "Judgment data has changed since execution.",
            [CONFIGURATIONS] => "Search configuration data has changed since execution.",
            _ => "One or more experiment inputs have changed since execution.",
        };
        json!({"status": "DRIFTED", "drifted_inputs": changed, "message": message})
    }
}

/// What a check says when something that the experiment used is not there any more.
#[must_use]
pub fn gone(what: Gone) -> Value {
    let (input, message) = match what {
        Gone::Queries => (QUERIES, "QuerySet has changed or is no longer available."),
        Gone::Judgment => (
            JUDGMENTS,
            "One or more judgments have changed or are no longer available.",
        ),
        Gone::Configuration => (
            CONFIGURATIONS,
            "One or more search configurations have changed or are no longer available.",
        ),
    };
    json!({"status": "DRIFTED", "drifted_inputs": [input], "message": message})
}

/// Something that an experiment used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gone {
    Queries,
    Judgment,
    Configuration,
}

#[cfg(test)]
mod tests;
