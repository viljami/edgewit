//! `_delete_by_query`, `_update_by_query` and `_reindex` with `wait_for_completion=false` in a cluster (ADR 0098).
//! The coordinating node starts a parent task and answers its id at once. Each data node runs its part as a child
//! task that names the parent (`parent_task_id`); the coordinator's own part checks the request first, so a bad one
//! is refused at once, as in OpenSearch. Once every part is done, the parent keeps their merged response, or the
//! first error, for `GET /_tasks/{id}`. Cancelling the parent cancels its children on every node.

use std::{sync::Arc, time::Duration};

use axum::{
    body::{Body, Bytes, to_bytes},
    extract::{Query, Request},
    http::{HeaderValue, Method, StatusCode, Uri, request::Parts},
    response::{IntoResponse, Response},
};
use edgewit_cluster::Member;
use edgewit_core::progress::Status;
use serde_json::{Value, json};

use super::{
    route::{Context, forward, forward_for, run_here, sum_into},
    take::{self, Take},
    throttled::{Told, shared, sharers, whole},
};
use crate::tasks::{Outcome, PARENT, Tasks, api::kept};

/// How long the coordinator waits for a node's part of a background task.
pub(super) const PART_TIMEOUT: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// How often the coordinator looks whether its task was cancelled.
const CANCEL_CHECK: Duration = Duration::from_millis(250);

/// Whether `uri` asks for a by-query or `_reindex` in the background.
#[must_use]
pub fn asked(uri: &Uri) -> bool {
    action(uri.path()).is_some() && last(uri, "wait_for_completion").as_deref() == Some("false")
}

/// Whether `uri` is that of a by-query or `_reindex`.
#[must_use]
pub fn is_job(uri: &Uri) -> bool {
    action(uri.path()).is_some()
}

/// The task action of a by-query or `_reindex` path.
fn action(path: &str) -> Option<&'static str> {
    let path = path.trim_end_matches('/');
    if path == "/_reindex" {
        Some("indices:data/write/reindex")
    } else if path.ends_with("/_delete_by_query") {
        Some("indices:data/write/delete/byquery")
    } else if path.ends_with("/_update_by_query") {
        Some("indices:data/write/update/byquery")
    } else {
        None
    }
}

/// The last value of parameter `name` in `uri`.
#[must_use]
pub fn last(uri: &Uri, name: &str) -> Option<String> {
    let Query(pairs) = Query::<Vec<(String, String)>>::try_from_uri(uri).ok()?;
    pairs
        .into_iter()
        .rev()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

/// `uri` with parameter `name` set to `value` alone: both are put in the query as they are, not escaped.
#[must_use]
pub fn replaced(uri: &Uri, name: &str, value: &str) -> Option<Uri> {
    let others = uri
        .query()
        .unwrap_or_default()
        .split('&')
        .filter(|pair| !pair.is_empty() && pair.split('=').next() != Some(name));
    let pair = format!("{name}={value}");
    let query: Vec<&str> = others.chain([pair.as_str()]).collect();
    format!("{}?{}", uri.path(), query.join("&")).parse().ok()
}

/// Starts the request as a parent task here and its parts on every data node, and answers the parent's id.
pub(super) async fn run(context: &Arc<Context>, parts: Parts, body: Bytes) -> Response {
    let Some(action) = action(parts.uri.path()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let tasks = Arc::clone(&context.cluster.running);
    let others: Vec<Member> = context
        .cluster
        .state()
        .live_members()
        .filter(|member| member.is_data() && member.id != context.cluster.local.id)
        .cloned()
        .collect();
    let mut part = Part {
        parts,
        body,
        parent: String::new(),
        takes: None,
    };
    let ask = || part.request(0, true);
    match take::agree(context, &others, ask, PART_TIMEOUT).await {
        Ok(takes) => part.takes = takes,
        Err(refused) => return refused,
    }
    let parent = tasks.start(action, String::new(), true);
    let parent_id = format!("{}:{}", tasks.node(), parent.id);
    let mut told = Told::new(&part.parts.uri, &parent_id);
    part.parts.uri = shared(&part.parts.uri, sharers(context, &others));
    part.parent.clone_from(&parent_id);
    let here = run_here(context, part.request(0, false)).await;
    let child = if here.status().is_success() {
        child_of(here).await
    } else {
        tasks.finish(parent.id, None);
        return here;
    };
    let Some(child) = child else {
        tasks.finish(parent.id, None);
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if let Some(task) = tasks.get(child) {
        let description = task["task"]["description"].as_str().unwrap_or_default();
        tasks.describe(parent.id, description.to_owned());
    }
    let pretty = last(&part.parts.uri, "pretty").is_some_and(|value| value != "false");
    let context = Arc::clone(context);
    let progress = parent.progress.unwrap_or_default();
    progress.pace().set(told.rate());
    let id = parent.id;
    let work = async move {
        let parts = async {
            let mine = outcome_of(&context.cluster.running, child).await;
            let theirs =
                futures_util::future::join_all((1..).zip(&others).map(|(at, member)| {
                    let request = part.request(at, true);
                    let context = &context;
                    async move {
                        remote(forward_for(context, member, request, PART_TIMEOUT).await).await
                    }
                }))
                .await;
            std::iter::once(mine).chain(theirs).collect::<Vec<_>>()
        };
        tokio::pin!(parts);
        let mut ticks = tokio::time::interval(CANCEL_CHECK);
        let outcomes = loop {
            tokio::select! {
                outcomes = &mut parts => break outcomes,
                _ = ticks.tick() => {
                    // Repeated, so a part that starts after the cancel is cancelled too.
                    if progress.is_cancelled() {
                        cancel(&context, &part.parent, &others).await;
                    } else {
                        told.follow(&progress, &context, &others).await;
                    }
                }
            }
        };
        let mut outcome = merged(outcomes);
        if let Ok(response) = &mut outcome {
            whole(response, progress.pace().throttle().rate);
            progress.set(counted(response));
        }
        context.cluster.running.finish(id, Some(outcome));
    };
    tokio::spawn(crate::opaque_id::carried_on(work));
    crate::render::json(&json!({"task": parent_id}), pretty)
}

/// The request of a node's part: waiting for it to finish or not, naming the parent task.
struct Part {
    parts: Parts,
    body: Bytes,
    parent: String,
    /// What this node and then the others take, when they agreed on it.
    takes: Option<Vec<Take>>,
}

impl Part {
    /// That of this node for 0, else of the others in their order.
    fn request(&self, at: usize, wait: bool) -> Request {
        let mut request = Request::new(Body::from(self.body.clone()));
        *request.method_mut() = self.parts.method.clone();
        *request.uri_mut() = replaced(&self.parts.uri, "wait_for_completion", &wait.to_string())
            .unwrap_or_else(|| self.parts.uri.clone());
        *request.headers_mut() = self.parts.headers.clone();
        *request.extensions_mut() = self.parts.extensions.clone();
        if let Ok(value) = HeaderValue::from_str(&self.parent) {
            request.headers_mut().insert(PARENT, value);
        }
        take::told(request, self.takes.as_deref(), at)
    }
}

/// The number of the task `{"task": "<node>:<number>"}` names.
pub(super) async fn child_of(response: Response) -> Option<u64> {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.ok()?;
    let body: Value = serde_json::from_slice(&bytes).ok()?;
    body["task"].as_str()?.rsplit_once(':')?.1.parse().ok()
}

/// The outcome of the task `child` of this node, once it is done.
pub(super) async fn outcome_of(tasks: &Tasks, child: u64) -> Outcome {
    if let Some(mut done) = tasks.watch(child) {
        drop(done.wait_for(|done| *done).await);
    }
    let mut task = tasks.get(child).unwrap_or_default();
    match task.get_mut("error") {
        Some(error) => Err(error.take()),
        None => Ok(task["response"].take()),
    }
}

/// The outcome of another node's part from its answer.
async fn remote(response: Response) -> Outcome {
    let success = response.status().is_success();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap_or_default();
    let mut body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    if success {
        Ok(kept(body))
    } else {
        Err(body["error"].take())
    }
}

/// The parent's outcome: the first error, else every part's response added up.
fn merged(outcomes: Vec<Outcome>) -> Outcome {
    let mut all = Value::Null;
    for outcome in outcomes {
        let response = outcome?;
        if all.is_null() {
            all = response;
        } else {
            sum_into(&mut all, response);
        }
    }
    Ok(all)
}

/// The counters of the whole request, from its merged `response`.
fn counted(response: &Value) -> Status {
    let count = |name: &str| response[name].as_u64().unwrap_or(0);
    Status {
        total: count("total"),
        created: count("created"),
        updated: count("updated"),
        deleted: count("deleted"),
        batches: count("batches"),
        version_conflicts: count("version_conflicts"),
        noops: count("noops"),
    }
}

/// Cancels the children of task `parent` here and on `others`.
async fn cancel(context: &Context, parent: &str, others: &[Member]) {
    context
        .cluster
        .running
        .cancel(None, |_, of| of == Some(parent));
    let path = format!("/_tasks/_cancel?parent_task_id={parent}");
    futures_util::future::join_all(others.iter().map(|member| {
        let mut request = Request::new(Body::empty());
        *request.method_mut() = Method::POST;
        if let Ok(uri) = path.parse() {
            *request.uri_mut() = uri;
        }
        async move { drop(forward(context, member, request).await) }
    }))
    .await;
}

#[cfg(test)]
mod tests;
