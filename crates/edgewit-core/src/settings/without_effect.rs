//! The settings clients, log shippers and their templates send that change nothing in Edgewit (ADR 0104): each is
//! checked and refused as OpenSearch does, stored, and shown again. None of them can change an answer: they tune how
//! OpenSearch stores its files, or when. [`HIDDEN`] (ADR 0110), [`ROUTING_SHARDS`] (ADR 0097) and
//! [`SEARCH_PIPELINE`] (ADR 0228) are kept with them, and do have an effect; so are those of vectors ([`knn`]),
//! those of files and merges ([`storage`]), of the slow logs ([`slow_logs`]), of queries
//! ([`queries`]), and [`DEFAULT_FIELD`] and [`HIGHLIGHTED`] (ADR 0237).

use std::time::Duration;

use super::{
    IndexSettings, at_least, boolean, default_fields::DEFAULT_FIELD, knn, queries, slow_logs,
    storage, time::time_at_least,
};
use crate::error::IndexError;

const CODEC: &str = "index.codec";
const CODECS: [&str; 4] = ["default", "lz4", "best_compression", "zlib"];
/// Edgewit syncs every write before it answers, which is `request`; `async` allows OpenSearch to lose writes.
const DURABILITY: &str = "index.translog.durability";
const SYNC_INTERVAL: &str = "index.translog.sync_interval";
const MIN_SYNC_INTERVAL: Duration = Duration::from_millis(100);
/// Kept here to be shown as given; [`IndexSettings::placement`] says what it does.
pub(super) const ROUTING_SHARDS: &str = "index.number_of_routing_shards";
/// The order indices recover in.
const PRIORITY: &str = "index.priority";
/// Only `false`, the default: `true` refuses updates and deletes in OpenSearch.
const APPEND_ONLY: &str = "index.append_only.enabled";

/// The search pipeline of a search that names none ([`IndexSettings::default_search_pipeline`]).
const SEARCH_PIPELINE: &str = "index.search.default_pipeline";

/// The longest value that highlighting splits into words ([`IndexSettings::highlighted`]).
const HIGHLIGHTED: &str = "index.highlight.max_analyzed_offset";
/// How many requests may wait for a refresh. They all may.
const REFRESH_LISTENERS: &str = "index.max_refresh_listeners";
/// How many `script_fields` a search may have ([`IndexSettings::max_script_fields`]).
const SCRIPT_FIELDS: &str = "index.max_script_fields";

/// Whether wildcards skip the index ([`IndexSettings::hidden`]).
pub const HIDDEN: &str = "index.hidden";

/// Marks the index of a feature store ([`IndexSettings::ltr_store`]).
const LTR_STORE: &str = "index.ltrstore_version";

impl IndexSettings {
    /// `index.ltrstore_version`, which the index of a feature store has (ADR 0347).
    #[must_use]
    pub fn ltr_store(&self) -> Option<u64> {
        self.without_effect.get(LTR_STORE)?.parse().ok()
    }

    /// `index.hidden`: a wildcard skips the index unless the request asks for hidden ones (ADR 0110).
    #[must_use]
    pub fn hidden(&self) -> bool {
        self.without_effect
            .get(HIDDEN)
            .is_some_and(|value| value == "true")
    }

    /// Sets [`HIDDEN`].
    pub(crate) fn hide(&mut self, hidden: bool) {
        self.without_effect
            .insert(HIDDEN.to_owned(), hidden.to_string());
    }

    /// `index.max_script_fields`: how many `script_fields` a search may have.
    #[must_use]
    pub fn max_script_fields(&self) -> usize {
        let given = self.without_effect.get(SCRIPT_FIELDS);
        given.and_then(|limit| limit.parse().ok()).unwrap_or(32)
    }

    /// `index.highlight.max_analyzed_offset`, if the index has it (ADR 0237).
    #[must_use]
    pub fn highlighted(&self) -> Option<usize> {
        self.without_effect.get(HIGHLIGHTED)?.parse().ok()
    }

    /// `index.search.default_pipeline` (ADR 0228).
    #[must_use]
    pub fn default_search_pipeline(&self) -> Option<&str> {
        self.without_effect.get(SEARCH_PIPELINE).map(String::as_str)
    }
}

/// Whether `key` is one of these settings.
pub(super) fn is_known(key: &str) -> bool {
    is_fixed(key)
        || knn::is_known(key)
        || storage::is_known(key)
        || slow_logs::is_known(key)
        || queries::is_known(key)
        || [
            DURABILITY,
            SYNC_INTERVAL,
            PRIORITY,
            HIDDEN,
            SEARCH_PIPELINE,
            DEFAULT_FIELD,
            HIGHLIGHTED,
            REFRESH_LISTENERS,
            SCRIPT_FIELDS,
        ]
        .contains(&key)
}

/// Whether `key` is one of these settings and fixed at creation.
pub(super) fn is_fixed(key: &str) -> bool {
    [CODEC, ROUTING_SHARDS, APPEND_ONLY, LTR_STORE].contains(&key) || knn::is_fixed(key)
}

/// Checks `value` as OpenSearch does.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`, and Edgewit's own for an append-only index.
pub(super) fn check(key: &str, value: &str) -> Result<(), IndexError> {
    match key {
        CODEC if !CODECS.contains(&value) => Err(IndexError::illegal_argument(format!(
            "unknown value for [{CODEC}] must be one of [{}] but was: {value}",
            CODECS.join(", ")
        ))),
        DURABILITY if !["REQUEST", "ASYNC"].contains(&value.to_uppercase().as_str()) => {
            Err(IndexError::illegal_argument(format!(
                "No enum constant org.opensearch.index.translog.Translog.Durability.{}",
                value.to_uppercase()
            )))
        }
        SYNC_INTERVAL => time_at_least(key, value, MIN_SYNC_INTERVAL).map(drop),
        ROUTING_SHARDS | HIGHLIGHTED => at_least(key, value, 1).map(drop),
        PRIORITY | REFRESH_LISTENERS | SCRIPT_FIELDS | LTR_STORE => {
            at_least(key, value, 0).map(drop)
        }
        HIDDEN => boolean(value).map(drop),
        key if knn::is_known(key) => knn::check(key, value),
        key if storage::is_known(key) => storage::check(key, value),
        key if slow_logs::is_known(key) => slow_logs::check(key, value),
        key if queries::is_known(key) => queries::check(key, value),
        APPEND_ONLY if boolean(value)? => Err(IndexError::illegal_argument(format!(
            "[{APPEND_ONLY}] is not supported by Edgewit"
        ))),
        _ => Ok(()),
    }
}

/// A new index's `number_of_routing_shards`, checked against its shards.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` when it is below the shards or no multiple of them.
pub(super) fn routing_shards(settings: &IndexSettings) -> Result<Option<u32>, IndexError> {
    let Some(routing) = settings.without_effect.get(ROUTING_SHARDS) else {
        return Ok(None);
    };
    let shards = settings.number_of_shards;
    let routing = at_least(ROUTING_SHARDS, routing, 1)?;
    if routing < shards {
        return Err(IndexError::illegal_argument(format!(
            "{ROUTING_SHARDS} [{routing}] must be >= index.number_of_shards [{shards}]"
        )));
    }
    if !routing.is_multiple_of(shards) {
        return Err(IndexError::illegal_argument(format!(
            "the number of source shards [{shards}] must be a factor of [{routing}]"
        )));
    }
    Ok(Some(routing))
}
