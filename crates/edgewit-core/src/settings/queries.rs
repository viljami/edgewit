//! The settings that say how an index is asked and written when a request does not (ADR 0287): whether a query may name
//! fields that the index lacks, what a `query_string` does with a value that a field cannot hold, how deep `nested`
//! queries go, how many words `_analyze` makes, and how many copies a write waits for.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use serde_json::Value;

use super::{IndexSettings, REPLICAS, at_least, boolean, flat};
use crate::{analysis::run, error::IndexError};

const LENIENT: &str = "index.query_string.lenient";
const ALLOW_UNMAPPED: &str = "index.query.parse.allow_unmapped_fields";
const UNMAPPED_AS_TEXT: &str = "index.percolator.map_unmapped_fields_as_text";
const DERIVED: &str = "index.query.derived_field.enabled";
const NESTED_DEPTH: &str = "index.query.max_nested_depth";
const TOKENS: &str = "index.analyze.max_token_count";
/// How many documents with `semantic` fields go to a model in one request, and the most that this may be (ADR 0510).
const EMBEDDED: &str = "index.neural_search.semantic_ingest_batch_size";
const MOST_EMBEDDED: u32 = 100;
const ACTIVE_SHARDS: &str = "index.write.wait_for_active_shards";
/// OpenSearch keeps it from older versions, and ignores it.
const MAPPER_DYNAMIC: &str = "index.mapper.dynamic";

/// The settings and OpenSearch's defaults.
pub(super) const DEFAULTS: [(&str, &str); 9] = [
    (EMBEDDED, "10"),
    (TOKENS, "10000"),
    (MAPPER_DYNAMIC, "true"),
    (NESTED_DEPTH, "20"),
    (ALLOW_UNMAPPED, "true"),
    (LENIENT, "false"),
    (DERIVED, "true"),
    (UNMAPPED_AS_TEXT, "false"),
    (ACTIVE_SHARDS, "1"),
];

/// How queries of an index are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryRules {
    /// Whether a `query_string` that does not say it leaves out a field that cannot hold its text.
    pub lenient: bool,
    /// Whether a query may name a field that the index does not have.
    pub allows_unmapped: bool,
    /// How many `nested` queries may be in each other.
    pub nested_depth: usize,
}

/// The copies of a shard that a write waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveCopies {
    All,
    Count(u32),
}

impl IndexSettings {
    #[must_use]
    pub fn query_rules(&self) -> QueryRules {
        QueryRules {
            lenient: self.given(LENIENT) == Some("true"),
            allows_unmapped: self.given(ALLOW_UNMAPPED) != Some("false"),
            nested_depth: self.number(NESTED_DEPTH, 20),
        }
    }

    /// Whether the queries of a `percolator` field may name fields that the index does not have (ADR 0291).
    #[must_use]
    pub fn maps_unmapped(&self) -> bool {
        self.given(UNMAPPED_AS_TEXT) == Some("true")
    }

    /// Whether searches may read derived fields (ADR 0503).
    #[must_use]
    pub fn allows_derived(&self) -> bool {
        self.given(DERIVED) != Some("false")
    }

    /// The most words that `_analyze` makes.
    #[must_use]
    pub fn max_tokens(&self) -> usize {
        self.number(TOKENS, run::MAX_TOKENS)
    }

    /// How many documents with `semantic` fields go to a model in one request.
    #[must_use]
    pub fn embedded_at_once(&self) -> usize {
        self.number(EMBEDDED, 10)
    }

    /// The copies that a write waits for when it does not say it.
    #[must_use]
    pub fn active_copies(&self) -> ActiveCopies {
        let given = self.given(ACTIVE_SHARDS).map(copies);
        given.and_then(Result::ok).unwrap_or(ActiveCopies::Count(1))
    }

    /// Refuses writes that wait for more copies than the index has.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`.
    pub fn check_active_copies(&self) -> Result<(), IndexError> {
        self.check_active_among(self.number_of_replicas)
    }

    /// [`Self::check_active_copies`] for a template with the settings `given`: one that does not say how many replicas
    /// an index has must do for an index without any.
    ///
    /// # Errors
    ///
    /// Those of [`Self::check_active_copies`].
    pub fn check_active_in_template(&self, given: &Value) -> Result<(), IndexError> {
        let says = |(key, _): &(String, Option<String>)| key == REPLICAS;
        let has = flat(given).iter().any(says);
        self.check_active_among(if has { self.number_of_replicas } else { 0 })
    }

    fn check_active_among(&self, replicas: u32) -> Result<(), IndexError> {
        let has = u64::from(replicas) + 1;
        match self.active_copies() {
            ActiveCopies::Count(count) if u64::from(count) > has => {
                Err(IndexError::illegal_argument(format!(
                    "invalid {ACTIVE_SHARDS}[{count}]: cannot be greater than number of shard copies [{has}]"
                )))
            }
            _ => Ok(()),
        }
    }

    fn given(&self, key: &str) -> Option<&str> {
        self.without_effect.get(key).map(String::as_str)
    }

    fn number(&self, key: &str, default: usize) -> usize {
        let given = self.given(key).and_then(|value| value.parse().ok());
        given.unwrap_or(default)
    }
}

/// Whether `key` is one of these settings.
pub(super) fn is_known(key: &str) -> bool {
    DEFAULTS.iter().any(|(name, _)| *name == key)
}

/// Whether `key` changes only while the index is closed.
pub(super) fn is_static(key: &str) -> bool {
    [LENIENT, ALLOW_UNMAPPED, UNMAPPED_AS_TEXT].contains(&key)
}

/// Checks `value` as OpenSearch does.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub(super) fn check(key: &str, value: &str) -> Result<(), IndexError> {
    match key {
        NESTED_DEPTH | TOKENS => at_least(key, value, 1).map(drop),
        ACTIVE_SHARDS => copies(value).map(drop),
        EMBEDDED if at_least(key, value, 1)? > MOST_EMBEDDED => {
            Err(IndexError::illegal_argument(format!(
                "Failed to parse value [{value}] for setting [{key}] must be <= {MOST_EMBEDDED}"
            )))
        }
        EMBEDDED => Ok(()),
        _ => boolean(value).map(drop),
    }
}

fn copies(value: &str) -> Result<ActiveCopies, IndexError> {
    if value == "all" {
        return Ok(ActiveCopies::All);
    }
    let count: i32 = value.parse().map_err(|_| {
        let why = format!("cannot parse ActiveShardCount[{value}]");
        IndexError::illegal_argument(why).with_caused_by(IndexError::number_format(value))
    })?;
    let count = u32::try_from(count)
        .map_err(|_| IndexError::illegal_argument("shard count cannot be a negative value"))?;
    Ok(ActiveCopies::Count(count))
}

#[cfg(test)]
mod tests;
