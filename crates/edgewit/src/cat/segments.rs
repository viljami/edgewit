//! `GET /_cat/segments[/{index}]` and `GET /_cat/recovery[/{index}]`: the segments of each shard this node holds,
//! and how each shard came to be on it.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-segments/>
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-recovery/>

use edgewit_core::settings::Level;
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    shard::maintenance::{Segment, segment_version},
};

use super::{PARAMS, answer};
use crate::{indices::blocking, node::Node, params};

type Params = Query<Vec<(String, String)>>;

const SEGMENTS: [&str; 14] = [
    "index",
    "shard",
    "prirep",
    "ip",
    "segment",
    "generation",
    "docs.count",
    "docs.deleted",
    "size",
    "size.memory",
    "committed",
    "searchable",
    "version",
    "compound",
];

const RECOVERY: [&str; 22] = [
    "index",
    "shard",
    "time",
    "type",
    "stage",
    "source_host",
    "source_node",
    "target_host",
    "target_node",
    "repository",
    "snapshot",
    "files",
    "files_recovered",
    "files_percent",
    "files_total",
    "bytes",
    "bytes_recovered",
    "bytes_percent",
    "bytes_total",
    "translog_ops",
    "translog_ops_recovered",
    "translog_ops_percent",
];

/// The shards of the open indices `expr` resolves to that this node serves, with their segments.
fn shards(
    engine: &Engine,
    expr: &str,
) -> Result<Vec<(IndexMeta, u32, Vec<Segment>)>, edgewit_core::error::IndexError> {
    let catalog = engine.catalog();
    let mut shards = Vec::new();
    for meta in catalog
        .resolve_for(expr, Level::MetadataRead)?
        .iter()
        .filter_map(|name| catalog.get(name))
    {
        if meta.closed {
            continue;
        }
        for (meta, shard) in engine.targets(&meta.name)? {
            shards.push((meta, shard.number(), shard.segments()?));
        }
    }
    Ok(shards)
}

async fn segments(
    engine: Arc<Engine>,
    node: &Node,
    expr: String,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(
        uri,
        query,
        &[
            PARAMS,
            &["bytes", "cluster_manager_timeout", "master_timeout"],
        ]
        .concat(),
    )?;
    let found = blocking(move || shards(&engine, &expr)).await?;
    let rows: Vec<(&IndexMeta, u32, usize, &Segment)> = found
        .iter()
        .flat_map(|(meta, number, segments)| {
            segments
                .iter()
                .enumerate()
                .map(move |(at, segment)| (meta, *number, at, segment))
        })
        .collect();
    let ip = node.publish_address().ip().to_string();
    let bytes = super::bytes(query);
    let version = segment_version();
    answer(
        query,
        "segments",
        &SEGMENTS,
        &rows,
        |(meta, number, at, segment), column| {
            Some(match column {
                "index" => meta.name.clone(),
                "shard" => number.to_string(),
                "prirep" => "p".to_owned(),
                "ip" => ip.clone(),
                "segment" => format!("_{at}"),
                "generation" => at.to_string(),
                "docs.count" => segment.docs.to_string(),
                "docs.deleted" => segment.deleted.to_string(),
                "size" => bytes(segment.bytes),
                "size.memory" => "0".to_owned(),
                "committed" | "searchable" => "true".to_owned(),
                "version" => version.clone(),
                _ => "false".to_owned(),
            })
        },
    )
}

/// Handles `GET /_cat/segments`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column.
#[utoipa::path(get, path = "/_cat/segments", responses((status = 200, description = "Each segment of each shard.")))]
pub async fn segments_all(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    segments(engine, &node, "_all".to_owned(), &uri, &query).await
}

/// Handles `GET /_cat/segments/{index}`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column, a 404 for a missing index.
#[utoipa::path(
    get,
    path = "/_cat/segments/{index}",
    params(("index" = String, Path, description = "An index expression.")),
    responses((status = 200, description = "Each segment of each shard."))
)]
pub async fn segments_some(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    segments(engine, &node, index, &uri, &query).await
}

async fn recovery(
    engine: Arc<Engine>,
    node: &Node,
    expr: String,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    let accepted = [
        "active_only",
        "bytes",
        "detailed",
        "time",
        "cluster_manager_timeout",
        "master_timeout",
    ];
    params::check(uri, query, &[PARAMS, &accepted].concat())?;
    let own = Arc::clone(&engine);
    let found = blocking(move || shards(&own, &expr)).await?;
    let ip = node.publish_address().ip().to_string();
    let shown = super::bytes(query);
    let times = super::times(query);
    answer(
        query,
        "recovery",
        &RECOVERY,
        &found,
        |(meta, number, segments), column| {
            let bytes: u64 = segments.iter().map(|segment| segment.bytes).sum();
            // An index created since this process started came from an empty store and copied nothing; one it
            // opened at startup recovered every file of its own store.
            let fresh = meta.creation_date >= node.started;
            let restored = engine.restored_at(meta, *number).is_some_and(|at| {
                at >= SystemTime::UNIX_EPOCH + Duration::from_millis(node.started)
            });
            let snapshot = meta.settings.searchable.as_ref();
            // An index searched from a snapshot has every file, and copied none.
            let fresh = fresh && snapshot.is_none();
            let (kind, percent) = if snapshot.is_some() {
                ("snapshot", "100.0%")
            } else if restored {
                ("remote_store", "100.0%")
            } else if fresh {
                ("empty_store", "0.0%")
            } else {
                ("existing_store", "100.0%")
            };
            Some(match column {
                "index" => meta.name.clone(),
                "shard" => number.to_string(),
                "time" => times(0),
                "type" => kind.to_owned(),
                "stage" => "done".to_owned(),
                "target_host" => ip.clone(),
                "target_node" => node.name.clone(),
                "files" | "files_recovered" | "translog_ops" | "translog_ops_recovered" => {
                    "0".to_owned()
                }
                "files_total" => if fresh { 0 } else { segments.len() }.to_string(),
                "bytes" | "bytes_recovered" => shown(0),
                "bytes_total" => shown(if fresh { 0 } else { bytes }),
                "files_percent" | "bytes_percent" => percent.to_owned(),
                "translog_ops_percent" => "100.0%".to_owned(),
                "repository" if let Some(of) = snapshot => of.repository.clone(),
                "snapshot" if let Some(of) = snapshot => of.snapshot.clone(),
                _ => "n/a".to_owned(),
            })
        },
    )
}

/// Handles `GET /_cat/recovery`: each shard this node holds recovered from its own store.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column.
#[utoipa::path(get, path = "/_cat/recovery", responses((status = 200, description = "How each shard recovered.")))]
pub async fn recovery_all(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    recovery(engine, &node, "_all".to_owned(), &uri, &query).await
}

/// Handles `GET /_cat/recovery/{index}`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column, a 404 for a missing index.
#[utoipa::path(
    get,
    path = "/_cat/recovery/{index}",
    params(("index" = String, Path, description = "An index expression.")),
    responses((status = 200, description = "How each shard recovered."))
)]
pub async fn recovery_some(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    recovery(engine, &node, index, &uri, &query).await
}
