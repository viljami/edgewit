//! The copy of a resize in a cluster (ADR 0151): a `_reindex` over every data node, which one node starts and checks.

use std::{sync::Arc, time::Duration};

use axum::http::HeaderValue;
use edgewit_core::{error::IndexError, progress::Progress};
use serde_json::{Map, Value};

use super::{
    background::{child_of, outcome_of},
    copy::reindex,
    jobs::{answer, request},
    route::{Context, broadcast, run_here},
};
use crate::{
    reindex::WHOLE,
    resize::{cancelled, failed, reindex_body},
};

/// How often a copy looks whether its task was cancelled.
const CANCEL_CHECK: Duration = Duration::from_millis(250);

/// Copies every document of `source` into `target`, and refreshes both.
///
/// # Errors
///
/// A document cannot be read or written, a shard of `source` is away, or `progress` is cancelled.
pub(super) async fn copy(
    context: &Arc<Context>,
    (source, target): (&str, &str),
    progress: &Progress,
) -> Result<(), IndexError> {
    refresh(context, source).await?;
    // In the background, since a node's part may take longer than one request between nodes may.
    let body = reindex_body(source, target).to_string();
    let mut request = request("/_reindex?wait_for_completion=false", body);
    let headers = request.headers_mut();
    headers.insert(WHOLE, HeaderValue::from_static("true"));
    let started = reindex(context, request).await;
    if !started.status().is_success() {
        return Err(io(answer(std::future::ready(started))
            .await
            .err()
            .unwrap_or_default()));
    }
    let tasks = &context.cluster.running;
    let Some(task) = child_of(started).await else {
        return Err(io("the copy did not start".to_owned()));
    };
    let done = outcome_of(tasks, task);
    tokio::pin!(done);
    let mut ticks = tokio::time::interval(CANCEL_CHECK);
    let done = loop {
        tokio::select! {
            done = &mut done => break done,
            _ = ticks.tick() => if progress.is_cancelled() {
                tasks.cancel(Some(task), |_, _| true);
            },
        }
    };
    let done = done.map_err(|error| {
        io(error["reason"]
            .as_str()
            .map_or_else(|| error.to_string(), str::to_owned))
    })?;
    if progress.is_cancelled() || done.get("canceled").is_some() {
        return Err(cancelled());
    }
    if let Some(failure) = done["failures"].get(0) {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        return Err(failed(
            &text(&failure["id"]),
            &text(&failure["cause"]["reason"]),
        ));
    }
    let count = count(context, source).await?;
    check(&done, &count)?;
    refresh(context, target).await
}

/// Checks that the copy `done` read every document that a `_count` of the source finds: a node that left, or a primary
/// that moved meanwhile, could have left some out.
fn check(done: &Value, count: &Map<String, Value>) -> Result<(), IndexError> {
    let shards_failed = count.get("_shards").map(|shards| &shards["failed"]);
    let found = count.get("count");
    if shards_failed.and_then(Value::as_u64) == Some(0) && found == done.get("total") {
        return Ok(());
    }
    Err(io(format!(
        "the copy read {} documents of {}: a shard was away or moved meanwhile, try again",
        done["total"],
        found.unwrap_or(&Value::Null)
    )))
}

async fn count(context: &Arc<Context>, index: &str) -> Result<Map<String, Value>, IndexError> {
    let request = request(&format!("/{index}/_count"), String::new());
    answer(run_here(context, request)).await.map_err(io)
}

async fn refresh(context: &Arc<Context>, index: &str) -> Result<(), IndexError> {
    let request = request(&format!("/{index}/_refresh"), String::new());
    answer(broadcast(context, request))
        .await
        .map_err(io)
        .map(|_| ())
}

fn io(reason: String) -> IndexError {
    std::io::Error::other(reason).into()
}

#[cfg(test)]
mod tests;
