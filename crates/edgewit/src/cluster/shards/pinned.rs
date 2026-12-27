//! The segments that points in time hold, for `_cat/pit_segments` (ADR 0404): every node reports the shards that its
//! contexts pin, and the points in time that it coordinates with the contexts they have on the nodes.

use std::sync::Arc;

use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use edgewit_core::{error::IndexError, shard::maintenance::Segment};
use serde::{Deserialize, Serialize};

use super::reported;
use crate::{
    cluster::{Cluster, route::Context as Node},
    contexts::{Context, Contexts},
    indices::blocking,
};

/// The transport path a node answers with what its own points in time hold.
pub const PATH: &str = "/_cluster_internal/shards/pinned";

/// A context of a point in time on one node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pinned {
    pub node: String,
    pub number: u64,
    /// The id that a client knows it by; none for a part of a point in time that another node coordinates.
    pub pit: Option<String>,
    /// The contexts it has on the nodes, each by its node and its number there.
    pub parts: Vec<(String, u64)>,
    pub copies: Vec<PinnedCopy>,
}

/// A shard copy as a point in time sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedCopy {
    pub index: String,
    pub uuid: String,
    pub shard: u32,
    pub segments: Vec<Segment>,
}

/// What the points in time of this node, `id`, hold.
fn local(contexts: &Contexts, id: &str) -> Result<Vec<Pinned>, IndexError> {
    contexts
        .pinned()
        .into_iter()
        .map(|(number, pit, context)| {
            let held = context.held.iter().flat_map(|held| held.nodes.clone());
            Ok(Pinned {
                node: id.to_owned(),
                number,
                pit,
                parts: held.collect(),
                copies: copies(&context)?,
            })
        })
        .collect()
}

fn copies(context: &Context) -> Result<Vec<PinnedCopy>, IndexError> {
    let targets = context.targets.iter();
    targets
        .filter_map(|(meta, shard)| Some((meta, shard, context.pins.get(&shard.pin().0)?)))
        .map(|(meta, shard, searcher)| {
            Ok(PinnedCopy {
                index: meta.name.clone(),
                uuid: meta.uuid.clone(),
                shard: shard.number(),
                segments: Segment::all(searcher)?,
            })
        })
        .collect()
}

/// What the points in time of this node, `id`, and of the other live nodes of `cluster` hold.
///
/// # Errors
///
/// This node cannot read a segment.
pub async fn gather(
    cluster: Option<&Cluster>,
    contexts: Arc<Contexts>,
    id: String,
) -> Result<Vec<Pinned>, Response> {
    let here = blocking(move || local(&contexts, &id));
    let there = async {
        match cluster {
            Some(cluster) => reported(cluster, PATH, |_| true).await,
            None => Vec::new(),
        }
    };
    let (here, there) = futures_util::future::join(here, there).await;
    let mut pinned = here.map_err(IntoResponse::into_response)?;
    pinned.extend(there);
    Ok(pinned)
}

/// The transport endpoint: what this node's points in time hold.
pub async fn endpoint(State(node): State<Arc<Node>>) -> Response {
    let contexts = Arc::clone(&node.cluster.contexts);
    let id = node.cluster.local.id.clone();
    match blocking(move || local(&contexts, &id)).await {
        Ok(pinned) => Json(pinned).into_response(),
        Err(err) => err.into_response(),
    }
}
