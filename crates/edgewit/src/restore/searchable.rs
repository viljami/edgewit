//! `"storage_type": "remote_snapshot"` of a restore (ADR 0143): the index is searched from the snapshot, on the nodes
//! with the `warm` role, and no node copies its documents. The first restore of a snapshot makes its segments here.

use edgewit_core::{
    engine::{Engine, index_from},
    error::{ErrorKind, IndexError},
    settings::searchable::Searchable,
    snapshot::layout::Info,
};
use serde_json::Value;

use super::{create_as_is, ignored};
use crate::{cluster::Cluster, node::Node};

/// Whether the restore `body` asks for it.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for another `storage_type`.
pub(super) fn asked(body: &Value) -> Result<bool, IndexError> {
    match &body["storage_type"] {
        Value::Null => Ok(false),
        Value::String(kind) if kind == "local" => Ok(false),
        Value::String(kind) if kind == "remote_snapshot" => Ok(true),
        other => {
            let shown = other
                .as_str()
                .map_or_else(|| other.to_string(), str::to_owned);
            Err(IndexError::illegal_argument(format!(
                "Invalid storage_type: {shown}"
            )))
        }
    }
}

/// Checks that a node can hold such an index, and that `body` keeps the shards of the snapshot `info` in `repository`.
///
/// # Errors
///
/// `illegal_argument_exception` without a node with the `warm` role, or with a node of an older release;
/// `snapshot_restore_exception` for a change of the number of shards.
pub(super) fn check(
    (node, cluster): (&Node, Option<&Cluster>),
    (repository, info): (&str, &Info),
    body: &Value,
) -> Result<(), IndexError> {
    let able = cluster.map_or_else(
        || node.roles.iter().any(|role| role == "warm"),
        |cluster| cluster.state().searches_snapshots(),
    );
    if !able {
        return Err(IndexError::illegal_argument(
            "a restore with storage_type [remote_snapshot] needs a node with the [warm] role, and every node on a \
             release that knows it",
        ));
    }
    let is_shards = |key: &str| key.trim_start_matches("index.") == "number_of_shards";
    let settings = body["index_settings"].as_object();
    let nested = settings.and_then(|settings| settings.get("index")?.as_object());
    let changes = [settings, nested]
        .into_iter()
        .flatten()
        .any(|settings| settings.keys().any(|key| is_shards(key)));
    let removes = ignored(&body["ignore_index_settings"])
        .into_iter()
        .any(is_shards);
    if changes || removes {
        let does = if changes { "modify" } else { "remove" };
        return Err(IndexError::of(
            ErrorKind::SnapshotRestoreException,
            format!(
                "[{repository}:{}/{}] cannot {does} UnmodifiableOnRestore setting [index.number_of_shards] on restore",
                info.snapshot, info.uuid
            ),
        ));
    }
    Ok(())
}

/// Creates the index `target` from `body` to be searched from the index `source` of the snapshot `info` in
/// `repository`, once that has segments. Returns its shards.
///
/// # Errors
///
/// The repository cannot be read or written, or the index not created.
pub(super) fn restore(
    engine: &Engine,
    (repository, info): (&str, &Info),
    (source, target): (&str, &str),
    mut body: Value,
) -> Result<u64, IndexError> {
    let of = Searchable {
        repository: repository.to_owned(),
        snapshot: info.snapshot.clone(),
        snapshot_uuid: info.uuid.clone(),
        index: source.to_owned(),
    };
    if let Some(settings) = body["settings"]["index"].as_object_mut() {
        // Its replicas read the same segments: there is nothing to replicate.
        settings.retain(|key, _| key != "replication" && !key.starts_with("replication."));
        for (key, value) in of.render() {
            settings.insert(key.to_owned(), value);
        }
    }
    edgewit_core::create_body::raise_limits(&mut body)?;
    let mappings = index_from(target, body.to_string().as_bytes())?.mappings;
    let shards = info.indices[source].shards;
    engine.build_searchable(&of, shards, &mappings)?;
    create_as_is(engine, target, &body)?;
    Ok(u64::from(shards))
}

#[cfg(test)]
mod tests;
