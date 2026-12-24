//! `_validate/query` in a cluster (ADR 0091): the coordinating node validates the query on a copy of the first shard
//! of each index, or with `all_shards` of every shard, on the nodes that hold them, as OpenSearch sends it to shards.
//! Each node compiles the query against its copy and answers the explanation or the error as text.

use std::{collections::HashSet, sync::Arc, time::Duration};

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_cluster::Member;
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    search::{
        self,
        validate::{Checked, shown},
    },
};
use serde::{Deserialize, Serialize};

use super::{Cluster, route::Context, search::plan_unread};
use crate::{error::OpenSearchError, preference::Pick};

/// The transport path of a node's part.
pub const PATH: &str = "/_cluster_internal/validate";

/// How long a node may take for its shards.
const TIMEOUT: Duration = Duration::from_secs(60);

/// What the coordinating node asks a node to validate.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ask {
    /// The index expression, as the client sent it.
    index: String,
    /// The `_validate/query` body, with the `q` parameters applied.
    body: Vec<u8>,
    /// The shards to validate on, by index uuid and shard number.
    shards: Vec<(String, u32)>,
}

/// One shard's result: the explanation, or the error as `_validate` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    pub index: String,
    pub uuid: String,
    pub shard: u32,
    pub result: Result<String, String>,
}

/// The shards' results, shown.
#[must_use]
pub fn show(checked: Vec<Checked>) -> Vec<Shown> {
    checked
        .into_iter()
        .map(|checked| Shown {
            index: checked.index,
            uuid: checked.uuid,
            shard: checked.shard,
            result: checked.result.map_err(|error| shown(&error)),
        })
        .collect()
}

/// A node's answer, in `postcard`.
#[derive(Debug, Clone, Serialize, Deserialize)]
enum Answer {
    Validated(Vec<Shown>),
    /// The error, as the HTTP API renders it.
    Failed {
        status: u16,
        body: String,
    },
}

/// Validates `body` on the first shard of each index `index` names, or on every shard with `all_shards`, wherever
/// a copy is: the results by index and shard.
///
/// # Errors
///
/// The index's resolution failure, a shard without a started copy (503), or a node's error.
pub async fn validate(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    index: &str,
    body: &[u8],
    all_shards: bool,
) -> Result<Vec<Shown>, Response> {
    let only = crate::preference::Only {
        first: !all_shards,
        ..crate::preference::Only::default()
    };
    let mut plan =
        plan_unread(cluster, engine, index, &only, &Pick::Any).map_err(OpenSearchError::from)?;
    let answers = plan
        .ask(cluster, |member, shards| {
            let ask = Ask {
                index: index.to_owned(),
                body: body.to_vec(),
                shards,
            };
            ask_node(cluster, engine, member, ask)
        })
        .await?;
    if let Some(shard) = plan.failed.first() {
        let error = IndexError::shard_unavailable(&shard.index, shard.number);
        return Err(OpenSearchError::from(error).into());
    }
    let mut all: Vec<Shown> = answers.into_iter().flatten().collect();
    all.sort_by(|a, b| (&a.index, a.shard).cmp(&(&b.index, b.shard)));
    Ok(all)
}

/// Has `member` validate `ask`.
async fn ask_node(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    member: Member,
    ask: Ask,
) -> Result<Vec<Shown>, Response> {
    let answer = if member.id == cluster.local.id {
        let engine = Arc::clone(engine);
        tokio::task::spawn_blocking(move || run(&engine, &ask))
            .await
            .unwrap_or_else(|err| failed(500, err.to_string()))
    } else {
        let bytes = postcard::to_allocvec(&ask)
            .map_err(|err| super::search::failed(500, err.to_string()))?;
        let headers = HeaderMap::new();
        let reply = cluster.client.send(
            &member.transport,
            Method::POST,
            PATH,
            &headers,
            Bytes::from(bytes),
            TIMEOUT,
        );
        match cluster.unless_gone(&member.id, reply).await {
            Ok(reply) if reply.status.is_success() => {
                postcard::from_bytes(&reply.body).unwrap_or_else(|err| failed(500, err.to_string()))
            }
            Ok(reply) => failed(
                reply.status.as_u16(),
                String::from_utf8_lossy(&reply.body).into_owned(),
            ),
            Err(err) => failed(503, err.to_string()),
        }
    };
    match answer {
        Answer::Validated(shown) => Ok(shown),
        Answer::Failed { status, body } => Err(super::search::failed(status, body)),
    }
}

fn failed(status: u16, body: String) -> Answer {
    Answer::Failed { status, body }
}

/// The transport endpoint of [`PATH`]: validates on the shards asked for, on this node.
pub async fn endpoint(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    let Ok(ask) = postcard::from_bytes::<Ask>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let engine = Arc::clone(&context.engine);
    let answer = tokio::task::spawn_blocking(move || run(&engine, &ask))
        .await
        .unwrap_or_else(|err| failed(500, err.to_string()));
    match postcard::to_allocvec(&answer) {
        Ok(bytes) => bytes.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Validates `ask` on its shards here.
fn run(engine: &Engine, ask: &Ask) -> Answer {
    let wanted: HashSet<(String, u32)> = ask.shards.iter().cloned().collect();
    let checked = || -> Result<Vec<Checked>, IndexError> {
        let (targets, filters) = engine.copy_targets(&ask.index, &wanted)?;
        let body = search::request::body_from_node(&ask.body)?;
        let query = search::request::count(body.as_ref())?;
        Ok(search::validate::validate(&targets, &query, &filters, true))
    };
    match checked() {
        Ok(checked) => Answer::Validated(show(checked)),
        Err(err) => {
            let error = OpenSearchError::from(err);
            failed(error.status().as_u16(), error.body().to_string())
        }
    }
}

#[cfg(test)]
mod tests;
