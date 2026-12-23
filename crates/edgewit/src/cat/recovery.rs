//! `GET /_cat/recovery[/{index}]`: how each shard copy came to be on its node, as `_recovery` knows it (ADR 0053), of the
//! whole cluster in one.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-recovery/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{catalog::IndexMeta, engine::Engine, shard::maintenance::Segment};

use super::{cluster::host_of, columns::RECOVERY, table::Cell};
use crate::{
    cluster::{Cluster, shards::segments::gather},
    node::Node,
    params,
    recovery::{Entry, Source, percent, recoveries},
};

type Params = Query<Vec<(String, String)>>;

/// What a copy had to get, and what it has.
struct Figures {
    kind: &'static str,
    /// Bytes copied from another node.
    copied: u64,
    /// Operations replayed.
    ops: u64,
    /// The copy's files and their size, copied or not.
    files: usize,
    bytes: u64,
}

impl Figures {
    fn of(entry: &Entry, segments: &[Segment]) -> Self {
        let bytes = segments.iter().map(|segment| segment.bytes).sum();
        let own = |kind| Self {
            kind,
            copied: 0,
            ops: 0,
            files: segments.len(),
            bytes,
        };
        match &entry.source {
            // A new index has no files to recover.
            Source::EmptyStore => Self {
                files: 0,
                bytes: 0,
                ..own("empty_store")
            },
            Source::ExistingStore => own("existing_store"),
            Source::RemoteStore => own("remote_store"),
            Source::Snapshot(_) => own("snapshot"),
            Source::Peer(peer) => Self {
                kind: "peer",
                copied: if peer.catch_up { 0 } else { peer.bytes },
                ops: if peer.catch_up { peer.ops } else { 0 },
                files: segments.len(),
                bytes: if peer.catch_up { bytes } else { peer.bytes },
            },
        }
    }
}

async fn recovery(
    (engine, cluster): (Arc<Engine>, Option<Arc<Cluster>>),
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
    let active_only = params::boolean(query, "active_only")?.unwrap_or(false);
    let own = Arc::clone(&engine);
    let found = recoveries(own, node, cluster.clone(), expr, active_only).await?;
    let held = gather(cluster.as_deref(), engine, node.id.clone()).await?;
    let rows: Vec<(&IndexMeta, &Entry, Figures)> = found
        .iter()
        .flat_map(|(meta, entries)| entries.iter().map(move |entry| (meta, entry)))
        .map(|(meta, entry)| {
            let copy = (meta.uuid.clone(), entry.shard, entry.target.id.clone());
            let segments = held.get(&copy).map_or(&[][..], Vec::as_slice);
            (meta, entry, Figures::of(entry, segments))
        })
        .collect();
    RECOVERY.answer(query, &rows, |(meta, entry, figures), column| {
        let whole = if figures.files == 0 && figures.copied == 0 {
            "0.0%".to_owned()
        } else {
            percent(1, 1)
        };
        let snapshot = meta.settings.searchable.as_ref();
        Some(match column {
            "index" => meta.name.as_str().into(),
            "shard" => Cell::Number(entry.shard.into()),
            "time" => Cell::Millis(entry.stop_ms.saturating_sub(entry.start_ms)),
            "type" => figures.kind.into(),
            "stage" => entry.stage().to_ascii_lowercase().into(),
            "source_host" if let Some(from) = &entry.from => host_of(&from.transport).into(),
            "source_node" if let Some(from) = &entry.from => from.name.as_str().into(),
            "target_host" => host_of(&entry.target.transport).into(),
            "target_node" => entry.target.name.as_str().into(),
            "files" | "files_recovered" => Cell::Number(0),
            "files_total" => Cell::Number(super::number(figures.files)),
            "bytes" | "bytes_recovered" => Cell::Bytes(figures.copied),
            "bytes_total" => Cell::Bytes(figures.bytes),
            "files_percent" | "bytes_percent" => whole.into(),
            "translog_ops" | "translog_ops_recovered" => Cell::Number(figures.ops),
            "translog_ops_percent" => "100.0%".into(),
            "repository" if let Some(of) = snapshot => of.repository.as_str().into(),
            "snapshot" if let Some(of) = snapshot => of.snapshot.as_str().into(),
            _ => "n/a".into(),
        })
    })
}

/// Handles `GET /_cat/recovery`: how each shard copy came to be where it is.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column.
#[utoipa::path(get, path = "/_cat/recovery", responses((status = 200, description = "How each shard recovered.")))]
pub async fn recovery_all(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    recovery((engine, cluster), &node, "_all".to_owned(), &uri, &query).await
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
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    recovery((engine, cluster), &node, index, &uri, &query).await
}
