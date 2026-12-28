//! The segments of every shard copy, for `_cat/segments` and `_cat/recovery`: each data node of a cluster reports its
//! own copies.

use std::{collections::HashMap, sync::Arc};

use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use edgewit_cluster::Member;
use edgewit_core::{engine::Engine, error::IndexError, shard::maintenance::Segment};
use serde::{Deserialize, Serialize};

use super::reported;
use crate::{
    cluster::{Cluster, route::Context},
    indices::blocking,
};

/// The transport path a node answers with the segments of its own shards.
pub const PATH: &str = "/_cluster_internal/shards/segments";

/// The segments by index uuid, shard number and node id.
pub type Segments = HashMap<(String, u32, String), Vec<Segment>>;

/// One shard copy on one node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopySegments {
    pub node: String,
    pub uuid: String,
    pub shard: u32,
    pub segments: Vec<Segment>,
}

/// The shard copies this node (`node`, its id) holds.
fn local(engine: &Engine, node: &str) -> Result<Vec<CopySegments>, IndexError> {
    engine
        .local_copies()?
        .into_iter()
        .map(|(meta, shard)| {
            Ok(CopySegments {
                node: node.to_owned(),
                uuid: meta.uuid,
                shard: shard.number(),
                segments: shard.segments()?,
            })
        })
        .collect()
}

/// The segments of the copies on this node, `id`, and on the other live data nodes of `cluster`.
///
/// # Errors
///
/// This node cannot read its own shards.
pub async fn gather(
    cluster: Option<&Cluster>,
    engine: Arc<Engine>,
    id: String,
) -> Result<Segments, Response> {
    let here = blocking(move || local(&engine, &id));
    let there = async {
        match cluster {
            Some(cluster) => reported(cluster, PATH, Member::is_data).await,
            None => Vec::new(),
        }
    };
    let (here, there) = futures_util::future::join(here, there).await;
    let here = here.map_err(IntoResponse::into_response)?;
    Ok(here
        .into_iter()
        .chain(there)
        .map(|copy| ((copy.uuid, copy.shard, copy.node), copy.segments))
        .collect())
}

/// The transport endpoint: the segments of this node's shard copies.
pub async fn endpoint(State(context): State<Arc<Context>>) -> Response {
    let engine = Arc::clone(&context.engine);
    let id = context.cluster.local.id.clone();
    match blocking(move || local(&engine, &id)).await {
        Ok(copies) => Json(copies).into_response(),
        Err(err) => err.into_response(),
    }
}
