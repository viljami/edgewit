//! `GET /_cat/segments[/{index}]`: the segments of every shard copy, of the whole cluster in one.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-segments/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    settings::Level,
    shard::maintenance::{Segment, segment_version},
};

use super::{cluster::host_of, columns::SEGMENTS, limits::Table, table::Cell};
use crate::{
    cluster::{Cluster, shards::segments::gather},
    indices::blocking,
    node::Node,
};

type Params = Query<Vec<(String, String)>>;

/// A segment of a copy, and its place among the copy's segments.
struct Row {
    index: String,
    shard: u32,
    primary: bool,
    ip: String,
    at: usize,
    segment: Segment,
}

async fn segments(
    (engine, cluster): (Arc<Engine>, Option<Arc<Cluster>>),
    node: &Node,
    expr: String,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    let accepted = ["bytes", "cluster_manager_timeout", "master_timeout"];
    if let Some(help) = SEGMENTS.check(uri, query, &accepted)? {
        return Ok(help);
    }
    Table::Segments.check(&engine, &expr)?;
    let catalog = Arc::clone(&engine);
    let indices = blocking(move || {
        let catalog = catalog.catalog();
        let names = catalog.resolve_for(&expr, Level::MetadataRead)?;
        Ok(names
            .iter()
            .filter_map(|name| catalog.get(name))
            .filter(|meta| !meta.closed)
            .collect::<Vec<_>>())
    })
    .await?;
    let held = gather(cluster.as_deref(), engine, node.id.clone()).await?;
    let state = cluster.map(|cluster| cluster.state());
    let own = node.publish_address().ip().to_string();
    let mut rows = Vec::new();
    for meta in &indices {
        for shard in 0..meta.settings.number_of_shards {
            // The primary first, then the others, each with its node's address.
            let copies: Vec<(String, bool, String)> = match &state {
                None => vec![(node.id.clone(), true, own.clone())],
                Some(state) => state
                    .copies(&meta.uuid, shard)
                    .into_iter()
                    .flat_map(|copies| {
                        copies
                            .holders()
                            .map(|id| (id, copies.primary.as_ref() == Some(id)))
                    })
                    .filter_map(|(id, primary)| {
                        let member = state.members.get(id)?;
                        Some((id.clone(), primary, host_of(&member.transport)))
                    })
                    .collect(),
            };
            for (id, primary, ip) in copies {
                let segments = held.get(&(meta.uuid.clone(), shard, id));
                rows.extend(
                    segments
                        .into_iter()
                        .flatten()
                        .enumerate()
                        .map(|(at, segment)| Row {
                            index: meta.name.clone(),
                            shard,
                            primary,
                            ip: ip.clone(),
                            at,
                            segment: *segment,
                        }),
                );
            }
        }
    }
    let version = segment_version();
    SEGMENTS.answer(query, &rows, |row, column| {
        Some(match column {
            "index" => row.index.as_str().into(),
            "shard" => Cell::Number(row.shard.into()),
            "prirep" => if row.primary { "p" } else { "r" }.into(),
            "ip" => row.ip.as_str().into(),
            _ => of_segment((row.at, &row.segment), &version, column),
        })
    })
}

/// What `column` shows of `segment`, which is at a place among those of its copy.
pub(super) fn of_segment((at, segment): (usize, &Segment), version: &str, column: &str) -> Cell {
    match column {
        "segment" => format!("_{at}").into(),
        "generation" => Cell::Number(super::number(at)),
        "docs.count" => Cell::Number(segment.docs),
        "docs.deleted" => Cell::Number(segment.deleted),
        "size" => Cell::Bytes(segment.bytes),
        "size.memory" => Cell::Number(0),
        "committed" | "searchable" => "true".into(),
        "version" => version.into(),
        _ => "false".into(),
    }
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
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    segments((engine, cluster), &node, "_all".to_owned(), &uri, &query).await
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
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    segments((engine, cluster), &node, index, &uri, &query).await
}
