//! Which matches each data node takes of a `_delete_by_query`, `_update_by_query` or `_reindex` with `max_docs` (ADR
//! 0479): the limit is that of the whole request, and with a sort its first documents may all be on one node. So the
//! coordinating node first asks every node what it would take, then tells each its share.

use std::{sync::Arc, time::Duration};

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_cluster::Member;
use edgewit_core::{
    error::IndexError,
    matches::pick::{First, shares},
};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};

use super::route::{Context, forward_for, run_here};
use crate::{error::OpenSearchError, indices::blocking};

/// The header with a node's [`Take`].
pub const TAKE: &str = "x-edgewit-take";

/// The first version whose nodes answer what they would take.
const SINCE: (u64, u64) = (34, 0);

const ASK: &str = "?";
const LATE: &str = "late";

/// What a node does with the matches of its shards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Take {
    /// Takes them, up to `max_docs`.
    All,
    /// Answers which it would take.
    Ask,
    /// Takes the first this many.
    First(u64),
    /// Takes none: the search took longer than its `timeout` on a node.
    Late,
}

impl Take {
    /// What `headers` ask for; only the nodes of a cluster send it.
    #[must_use]
    pub fn of(is_clustered: bool, headers: &HeaderMap) -> Self {
        let given = headers.get(TAKE).filter(|_| is_clustered);
        match given.and_then(|value| value.to_str().ok()) {
            Some(ASK) => Self::Ask,
            Some(LATE) => Self::Late,
            Some(count) => count.parse().map_or(Self::All, Self::First),
            None => Self::All,
        }
    }

    /// The `max_docs` of a request that has `max_docs`, on this node.
    #[must_use]
    pub fn limit(self, max_docs: Option<u64>) -> Option<u64> {
        match self {
            Self::First(count) => Some(count),
            Self::All | Self::Ask | Self::Late => max_docs,
        }
    }

    fn header(self) -> HeaderValue {
        match self {
            Self::First(count) => count.into(),
            Self::Late => HeaderValue::from_static(LATE),
            Self::All | Self::Ask => HeaderValue::from_static(ASK),
        }
    }
}

/// A node's answer, in `postcard`.
#[derive(Serialize, Deserialize)]
struct Would {
    max_docs: u64,
    first: First,
}

/// Answers what this node would take of a request with `max_docs`, which `find` finds up to a limit.
///
/// # Errors
///
/// Those of the search.
pub(crate) async fn answer(
    max_docs: Option<u64>,
    find: impl FnOnce(u64) -> Result<First, IndexError> + Send + 'static,
) -> Result<Response, Response> {
    let would = match max_docs {
        // Every node takes all it has.
        None => None,
        Some(max_docs) => {
            let first = blocking(move || find(max_docs)).await?;
            Some(Would { max_docs, first })
        }
    };
    postcard::to_allocvec(&would)
        .map(IntoResponse::into_response)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// What this node and then each of `others` take of the request that `build` makes; `None` when each takes all it
/// finds.
///
/// # Errors
///
/// The answer of the first node that refuses the request.
pub(super) async fn agree(
    context: &Arc<Context>,
    others: &[Member],
    build: impl Fn() -> Request,
    timeout: Duration,
) -> Result<Option<Vec<Take>>, Response> {
    let ask = || {
        let mut request = build();
        request.headers_mut().insert(TAKE, Take::Ask.header());
        request
    };
    let Some(here) = read(run_here(context, ask()).await).await? else {
        return Ok(None);
    };
    if !context.cluster.state().all_have(SINCE) {
        if here.first.keys.is_some() {
            let what = "a sort with max_docs";
            let checked = context.engine.check_since(what, SINCE);
            checked.map_err(OpenSearchError::from)?;
        }
        return Ok(None);
    }
    let limit = here.max_docs;
    let answers = others.iter();
    let answers = answers.map(|member| forward_for(context, member, ask(), timeout));
    let mut nodes = vec![here.first];
    for answer in join_all(answers).await {
        nodes.push(
            read(answer)
                .await?
                .map_or_else(First::default, |would| would.first),
        );
    }
    if nodes.iter().any(|first| first.timed_out) {
        return Ok(Some(vec![Take::Late; nodes.len()]));
    }
    let shares = shares(&nodes, limit).into_iter();
    Ok(Some(shares.map(Take::First).collect()))
}

/// What the node that answered `response` would take.
async fn read(response: Response) -> Result<Option<Would>, Response> {
    if !response.status().is_success() {
        return Err(response);
    }
    let failed = || StatusCode::INTERNAL_SERVER_ERROR.into_response();
    let body = to_bytes(response.into_body(), usize::MAX).await;
    let body = body.map_err(|_| failed())?;
    postcard::from_bytes(&body).map_err(|_| failed())
}

/// `request` for the node at `at` among those that `takes` were agreed for.
pub(super) fn told(mut request: Request<Body>, takes: Option<&[Take]>, at: usize) -> Request<Body> {
    if let Some(take) = takes.and_then(|takes| takes.get(at)) {
        request.headers_mut().insert(TAKE, take.header());
    }
    request
}

#[cfg(test)]
mod tests;
