//! An index as OpenSearch's `GET /{index}` shows it (ADR 0005), shared by every GET-like route.

use serde_json::{Value, json};

use crate::{catalog::IndexMeta, settings::searchable::Searchable, template::body::place};

/// What OpenSearch 3.10.1 reports as `index.version.created`; not stored, since it never varies (ADR 0005).
const VERSION_CREATED: &str = "137317927";

/// The value under the index's name in the `GET /{index}` body. Settings are strings, as OpenSearch renders them;
/// `refresh_interval` only when the create body gave it.
#[must_use]
pub fn index(meta: &IndexMeta) -> Value {
    let mut settings = json!({
        "creation_date": meta.creation_date.to_string(),
        "number_of_replicas": meta.settings.number_of_replicas.to_string(),
        "number_of_shards": meta.settings.number_of_shards.to_string(),
        "provided_name": meta.name,
        "replication": { "type": if meta.settings.segment_replication { "SEGMENT" } else { "DOCUMENT" } },
        "uuid": meta.uuid,
        "version": { "created": VERSION_CREATED },
    });
    if let Some(size) = meta.settings.routing_partition_size {
        settings["routing_partition_size"] = size.to_string().into();
    }
    if let Some(copies) = meta.settings.search_replicas {
        settings["number_of_search_replicas"] = copies.to_string().into();
    }
    if let Some(remote) = &meta.settings.remote_store {
        settings["remote_store"] = json!({
            "enabled": "true",
            "segment": { "repository": remote.segments },
            "translog": { "repository": remote.translog },
        });
    }
    for (key, value) in meta.settings.searchable.iter().flat_map(Searchable::render) {
        settings[key] = value;
    }
    if let Some(tiering) = &meta.settings.tiering {
        tiering.render(&mut settings);
    }
    if let Some(expand) = &meta.settings.auto_expand_replicas {
        settings["auto_expand_replicas"] = expand.as_str().into();
    }
    if let Some(pipeline) = &meta.settings.default_pipeline {
        settings["default_pipeline"] = pipeline.as_str().into();
    }
    if let Some(pipeline) = &meta.settings.final_pipeline {
        settings["final_pipeline"] = pipeline.as_str().into();
    }
    for (filter, value) in &meta.settings.routing_allocation {
        if let Some((group, attribute)) = filter.split_once('.') {
            settings["routing"]["allocation"][group][attribute] = value.as_str().into();
        }
    }
    if let Some(limit) = meta.settings.shards_per_node {
        settings["routing"]["allocation"]["total_shards_per_node"] = limit.to_string().into();
    }
    meta.settings.enabled.render(&mut settings);
    for (key, value) in &meta.settings.without_effect {
        let name = key.trim_start_matches("index.");
        *place(&mut settings, name) = crate::settings::default_fields::shown(key, value);
    }
    if let Some(blocks) = meta.settings.render_blocks() {
        settings["blocks"] = blocks;
    }
    if let Some(leader) = &meta.settings.follower_of {
        settings["plugins"]["replication"]["follower"]["leader_index"] = leader.as_str().into();
    }
    if let Some(timeout) = &meta.settings.delayed_timeout {
        settings["unassigned"] = json!({ "node_left": { "delayed_timeout": timeout } });
    }
    if !meta.settings.analysis.is_empty() {
        settings["analysis"] = meta.settings.analysis.render();
    }
    if !meta.settings.sorted.is_empty() {
        settings["sort"] = meta.settings.sorted.render();
    }
    if !meta.settings.similarity.is_empty() {
        settings["similarity"] = meta.settings.similarity.render();
    }
    meta.settings.ingestion.render(&mut settings);
    meta.settings.limits.render(&mut settings);
    meta.settings.lenient.render(&mut settings);
    if let Some(interval) = &meta.settings.refresh_interval {
        settings["refresh_interval"] = interval.as_str().into();
    }
    if let Some(days) = meta.settings.retention_days {
        settings["data"] = json!({ "retention": days.to_string() });
    }
    if meta.settings.rollup_index {
        settings["plugins"]["rollup_index"] = json!("true");
    }
    if let Some(alias) = &meta.settings.rollover_alias {
        settings["plugins"]["index_state_management"]["rollover_alias"] = json!(alias);
    }
    if let Some(skip) = meta.settings.rollover_skip {
        settings["plugins"]["index_state_management"]["rollover_skip"] = json!(skip.to_string());
    }
    if meta.closed {
        settings["verified_before_close"] = json!("true");
    }
    if let Some(field) = &meta.settings.timestamp_field {
        settings["timestamp_field"] = field.as_str().into();
    }
    json!({
        "aliases": meta
            .aliases
            .iter()
            .map(|(name, alias)| (name.clone(), alias.render()))
            .collect::<serde_json::Map<_, _>>(),
        "mappings": meta.mappings.render(),
        "settings": { "index": settings }
    })
}

#[cfg(test)]
mod tests;
