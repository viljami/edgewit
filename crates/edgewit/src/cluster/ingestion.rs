//! Indices that read streams in a cluster (ADR 0491). The node with the primary of a shard reads its partition. Its replicas
//! keep how far it has read, so that the one that takes over reads on from there: a replica knows a place only once it has
//! the documents before it.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use edgewit_cluster::{Member, state::Copies};
use edgewit_core::{engine::Engine, ingestion::Position};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};

use super::{
    Cluster,
    replication::{Records, check},
    route::Context,
};
use crate::{ingestion::Seen, node::Node};

/// The first version whose nodes read streams in a cluster.
pub const SINCE: (u64, u64) = (35, 1);

/// The transport path on which a replica hears how far its primary has read.
pub const KEEP: &str = "/_cluster_internal/ingestion/position";
/// The transport path that asks a node what its readers are at.
pub const SEEN: &str = "/_cluster_internal/ingestion/seen";

/// How long a node may take to answer.
const TIMEOUT: Duration = Duration::from_secs(5);

/// How far the primary has read, for a replica of its shard.
#[derive(Debug, Serialize, Deserialize)]
pub struct Place {
    /// Which shard, and who says so.
    of: Records,
    position: Position,
}

impl Place {
    fn new(
        cluster: &Cluster,
        copies: &Copies,
        uuid: &str,
        shard: u32,
        position: &Position,
    ) -> Self {
        Self {
            of: Records {
                uuid: uuid.to_owned(),
                shard,
                term: copies.term,
                primary: cluster.local.id.clone(),
                state_version: cluster.synced(),
                records: Vec::new(),
                next_seq_no: None,
                repair: None,
                waits: false,
                again: false,
            },
            position: position.clone(),
        }
    }

    async fn send(&self, cluster: &Cluster, member: &Member) -> Result<(), String> {
        let sent = cluster
            .client
            .post_json::<_, ()>(&member.transport, KEEP, self, TIMEOUT);
        let sent = cluster.unless_gone(&member.id, sent).await;
        sent.map_err(|error| error.message)
    }
}

/// Has the replicas of shard `shard` of the index `uuid` keep that this node, its primary, is at `position`. Returns
/// whether each one in sync heard it. The others may be about to be, after [`hand_over`] looked at an earlier place.
pub(crate) async fn keep(cluster: &Cluster, uuid: &str, shard: u32, position: &Position) -> bool {
    let state = cluster.state();
    let Some(copies) = state.copies(uuid, shard) else {
        return false;
    };
    let place = Place::new(cluster, copies, uuid, shard, position);
    let members = state.live_members();
    let replicas = members.filter(|member| copies.replicas.contains(&member.id));
    let sends = replicas.map(|member| async {
        let sent = place.send(cluster, member).await;
        if let Err(why) = &sent {
            tracing::debug!(
                "a replica of [{uuid}][{shard}] did not hear how far it is read: {why}"
            );
        }
        sent.is_ok() || !copies.in_sync.contains(&member.id)
    });
    join_all(sends).await.into_iter().all(|heard| heard)
}

/// Tells the replica on `node` how far this node has read shard `shard` of the index `uuid`, before it counts as in sync.
///
/// # Errors
///
/// It did not hear it.
pub(super) async fn hand_over(
    cluster: &Cluster,
    engine: &Engine,
    (uuid, shard): (&str, u32),
    node: &str,
) -> Result<(), String> {
    let metas = engine.catalog().list();
    let meta = metas.iter().find(|meta| meta.uuid == uuid);
    let Some(meta) = meta.filter(|meta| meta.settings.ingestion.is_on()) else {
        return Ok(());
    };
    let position = engine.position(meta, shard);
    let Some(position) = position.map_err(|error| error.to_string())? else {
        return Ok(());
    };
    let state = cluster.state();
    let (Some(copies), Some(member)) = (state.copies(uuid, shard), state.members.get(node)) else {
        return Err(format!("no copy on [{node}]"));
    };
    let place = Place::new(cluster, copies, uuid, shard, &position);
    place.send(cluster, member).await
}

/// The transport endpoint of [`KEEP`].
pub async fn take(State(context): State<Arc<Context>>, Json(place): Json<Place>) -> Response {
    if let Err(response) = check(&context.cluster, &place.of).await {
        return response;
    }
    let engine = Arc::clone(&context.engine);
    let kept = tokio::task::spawn_blocking(move || {
        let metas = engine.catalog().list();
        let meta = metas.iter().find(|meta| meta.uuid == place.of.uuid);
        meta.map_or(Ok(()), |meta| {
            engine.keep_position(meta, place.of.shard, &place.position)
        })
    });
    match kept.await {
        Ok(Ok(())) => Json(()).into_response(),
        Ok(Err(error)) => (StatusCode::SERVICE_UNAVAILABLE, error.to_string()).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The transport endpoint of [`SEEN`].
pub async fn seen(
    State(context): State<Arc<Context>>,
    Json(uuids): Json<Vec<String>>,
) -> Json<Vec<(String, u32, Seen)>> {
    Json(context.node.ingestion.seen(&uuids))
}

/// What the readers of the indices `uuids` are at, by index and shard, and on which node, over the whole cluster.
pub(crate) async fn ask(
    node: &Node,
    cluster: Option<&Cluster>,
    uuids: &[String],
) -> BTreeMap<(String, u32), (Seen, String)> {
    let mut all = Vec::new();
    all.push((node.name.clone(), node.ingestion.seen(uuids)));
    if let Some(cluster) = cluster {
        let state = cluster.state();
        let others = state
            .live_members()
            .filter(|member| member.is_data() && member.id != cluster.local.id);
        let answers = others.map(|member| async move {
            let asked = cluster.client.post_json::<_, Vec<(String, u32, Seen)>>(
                &member.transport,
                SEEN,
                &uuids,
                TIMEOUT,
            );
            let answer = cluster.unless_gone(&member.id, asked).await;
            (member.name.clone(), answer.unwrap_or_default())
        });
        all.extend(join_all(answers).await);
    }
    let all = all.into_iter().flat_map(|(name, seen)| {
        seen.into_iter()
            .map(move |(uuid, number, seen)| ((uuid, number), (seen, name.clone())))
    });
    all.collect()
}

/// The name of the node with the primary of shard `shard` of the index `uuid`.
pub(crate) fn holder(cluster: &Cluster, uuid: &str, shard: u32) -> Option<String> {
    let state = cluster.state();
    let primary = state.copies(uuid, shard)?.primary.as_ref()?;
    Some(state.members.get(primary)?.name.clone())
}
