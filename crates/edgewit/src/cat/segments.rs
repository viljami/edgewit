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

use super::{
    columns::{RECOVERY, SEGMENTS},
    table::Cell,
};
use crate::{indices::blocking, node::Node};

type Params = Query<Vec<(String, String)>>;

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
    let accepted = ["bytes", "cluster_manager_timeout", "master_timeout"];
    if let Some(help) = SEGMENTS.check(uri, query, &accepted)? {
        return Ok(help);
    }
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
    let version = segment_version();
    SEGMENTS.answer(query, &rows, |(meta, number, at, segment), column| {
        Some(match column {
            "index" => meta.name.as_str().into(),
            "shard" => Cell::Number(u64::from(*number)),
            "prirep" => "p".into(),
            "ip" => ip.as_str().into(),
            "segment" => format!("_{at}").into(),
            "generation" => Cell::Number(super::number(*at)),
            "docs.count" => Cell::Number(segment.docs),
            "docs.deleted" => Cell::Number(segment.deleted),
            "size" => Cell::Bytes(segment.bytes),
            "size.memory" => Cell::Number(0),
            "committed" | "searchable" => "true".into(),
            "version" => version.as_str().into(),
            _ => "false".into(),
        })
    })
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
    if let Some(help) = RECOVERY.check(uri, query, &accepted)? {
        return Ok(help);
    }
    let own = Arc::clone(&engine);
    let found = blocking(move || shards(&own, &expr)).await?;
    let ip = node.publish_address().ip().to_string();
    RECOVERY.answer(query, &found, |(meta, number, segments), column| {
        let bytes: u64 = segments.iter().map(|segment| segment.bytes).sum();
        // An index created since this process started came from an empty store and copied nothing; one it
        // opened at startup recovered every file of its own store.
        let fresh = meta.creation_date >= node.started;
        let restored = engine
            .restored_at(meta, *number)
            .is_some_and(|at| at >= SystemTime::UNIX_EPOCH + Duration::from_millis(node.started));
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
            "index" => meta.name.as_str().into(),
            "shard" => Cell::Number(u64::from(*number)),
            "time" => Cell::Millis(0),
            "type" => kind.into(),
            "stage" => "done".into(),
            "target_host" => ip.as_str().into(),
            "target_node" => node.name.as_str().into(),
            "files" | "files_recovered" | "translog_ops" | "translog_ops_recovered" => {
                Cell::Number(0)
            }
            "files_total" => Cell::Number(if fresh {
                0
            } else {
                super::number(segments.len())
            }),
            "bytes" | "bytes_recovered" => Cell::Bytes(0),
            "bytes_total" => Cell::Bytes(if fresh { 0 } else { bytes }),
            "files_percent" | "bytes_percent" => percent.into(),
            "translog_ops_percent" => "100.0%".into(),
            "repository" if let Some(of) = snapshot => of.repository.as_str().into(),
            "snapshot" if let Some(of) = snapshot => of.snapshot.as_str().into(),
            _ => "n/a".into(),
        })
    })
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
