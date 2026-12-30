//! What `GET /{index}/_settings?include_defaults=true` shows for the settings an index was not given: OpenSearch's
//! defaults of the OpenSearch settings Edgewit has.

use serde_json::{Map, Value};

/// The settings and their defaults, by their `index.` names.
const DEFAULTS: &[(&str, &str)] = &[
    ("index.append_only.enabled", "false"),
    ("index.auto_expand_replicas", "false"),
    ("index.blocks.metadata", "false"),
    ("index.blocks.read", "false"),
    ("index.blocks.read_only", "false"),
    ("index.blocks.read_only_allow_delete", "false"),
    ("index.blocks.write", "false"),
    ("index.codec", "default"),
    ("index.default_pipeline", "_none"),
    ("index.final_pipeline", "_none"),
    ("index.highlight.max_analyzed_offset", "1000000"),
    // What OpenSearch shows, though its number fields coerce when the setting is not given.
    ("index.mapping.coerce", "false"),
    ("index.mapping.depth.limit", "20"),
    ("index.mapping.field_name_length.limit", "50000"),
    ("index.mapping.ignore_malformed", "false"),
    ("index.mapping.nested_fields.limit", "50"),
    ("index.mapping.nested_objects.limit", "10000"),
    ("index.mapping.total_fields.limit", "1000"),
    ("index.max_adjacency_matrix_filters", "100"),
    ("index.max_docvalue_fields_search", "100"),
    ("index.max_inner_result_window", "100"),
    ("index.max_ngram_diff", "1"),
    ("index.max_refresh_listeners", "1000"),
    ("index.max_regex_length", "1000"),
    ("index.max_rescore_window", "10000"),
    ("index.max_result_window", "10000"),
    ("index.max_script_fields", "32"),
    ("index.max_shingle_diff", "3"),
    ("index.max_slices_per_pit", "1024"),
    ("index.max_slices_per_scroll", "1024"),
    ("index.max_terms_count", "65536"),
    ("index.priority", "1"),
    ("index.query.default_field", "[\"*\"]"),
    ("index.refresh_interval", "1s"),
    ("index.routing.allocation.enable", "all"),
    ("index.routing.allocation.total_shards_per_node", "-1"),
    ("index.routing.rebalance.enable", "all"),
    ("index.search.default_pipeline", "_none"),
    ("index.sort.missing", "[]"),
    ("index.sort.mode", "[]"),
    ("index.sort.order", "[]"),
    ("index.translog.durability", "REQUEST"),
    ("index.translog.sync_interval", "5s"),
    ("index.unassigned.node_left.delayed_timeout", "1m"),
];

/// The defaults of the settings that are not in `given`, an index's own settings by their `index.` names.
#[must_use]
pub fn missing_from(given: &Map<String, Value>) -> Map<String, Value> {
    let known = DEFAULTS
        .iter()
        .copied()
        .chain(super::slow_logs::DEFAULTS)
        .chain(super::queries::DEFAULTS)
        .chain(super::storage::defaults())
        .chain(super::ingestion::DEFAULTS);
    known
        .filter(|(name, _)| !given.contains_key(*name))
        .map(|(name, default)| {
            (
                (*name).to_owned(),
                super::default_fields::shown(name, default),
            )
        })
        .collect()
}
