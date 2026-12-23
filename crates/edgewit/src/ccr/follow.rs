//! The follower's side of cross-cluster replication (ADR 0087): while this node is the cluster manager, it reads each
//! running follower's leader change feed and replays it into the follower with `_bulk` over the cluster, then stores
//! the cursor in `replication.json` and publishes it. Replaying a change twice is harmless: each change is its
//! document's latest state.

use std::{sync::Arc, time::Duration};

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{HeaderValue, Method, StatusCode, header},
};
use edgewit_core::{bulk::source_line, changes::MAX_SIZE};
use serde_json::{Value, json};

use super::{
    REPLAY,
    leader::{self, Answer, Ask, Change},
    store::{self, Follower, Status},
};
use crate::{cluster::route::Context, remote::configured};

/// How often the manager reads the leaders.
pub const EVERY: Duration = Duration::from_secs(1);

/// What one read of a leader led to.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Changes were replayed up to `next`; `caught_up` when that is every change the leader had.
    Replayed {
        next: String,
        visible: u64,
        caught_up: bool,
    },
    /// The leader no longer keeps the deletes the cursor needs: read again from the start.
    Expired,
    /// A failure the replication cannot get past by itself.
    Pause(String),
    /// A failure worth retrying, such as an unreachable leader.
    Retry(String),
    /// The follower index is gone, or no longer a follower: the replication ends.
    Gone,
}

/// Replays the leaders' changes every [`EVERY`] while this node is the cluster manager.
pub async fn run(context: Arc<Context>) {
    let mut every = tokio::time::interval(EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        if !context.cluster.is_leader() {
            context.cluster.replication.forget_followers();
            continue;
        }
        // A read-only cluster gets no replayed writes and no new followers (ADR 0133).
        if context.node.settings.guards().blocked() {
            continue;
        }
        let followers = match store::load(&context.node.data_dir) {
            Ok(followers) => followers,
            Err(err) => {
                tracing::warn!(
                    "cross-cluster replication: cannot read {}: {err}",
                    store::FILE
                );
                continue;
            }
        };
        for (name, follower) in followers {
            if follower.status == Status::Paused {
                continue;
            }
            let step = step(&context, &name, &follower).await;
            if let Step::Retry(reason) = &step {
                tracing::warn!("cross-cluster replication of [{name}]: {reason}");
                continue;
            }
            if let Err(reason) = record(&context, &name, &follower, step).await {
                tracing::warn!("cross-cluster replication of [{name}]: {reason}");
            }
        }
    }
}

/// Reads one page of `follower`'s leader and replays it into the follower index `name`.
async fn step(context: &Arc<Context>, name: &str, follower: &Follower) -> Step {
    let catalog = context.engine.catalog();
    if catalog
        .get(name)
        .is_none_or(|meta| meta.settings.follower_of.is_none())
    {
        return Step::Gone;
    }
    let remotes = configured(&context.cluster.settings.flat());
    let Some(remote) = remotes.get(&follower.leader_alias) else {
        return Step::Pause(format!(
            "AutoPaused: no such remote cluster: [{}]",
            follower.leader_alias
        ));
    };
    let ask = Ask {
        index: follower.leader_index.clone(),
        since: follower.cursor.clone(),
        size: MAX_SIZE,
        user: follower.user.clone(),
    };
    let answer = leader::ask(&context.cluster, remote, leader::CHANGES, &ask).await;
    let counts = &context.cluster.replication;
    match &answer {
        Ok(Answer::Changes { changes, .. }) => {
            counts.follow(name, |of| of.read += changes.len() as u64);
        }
        _ => counts.follow(name, |of| of.failed_reads += 1),
    }
    let (changes, next, visible) = match answer {
        Ok(Answer::Changes {
            changes,
            next,
            visible,
        }) => (changes, next, visible),
        Ok(_) => return Step::Retry("the leader answered something else".to_owned()),
        Err(response) if response.status() == StatusCode::GONE => return Step::Expired,
        Err(response) => {
            let status = response.status();
            let reason = reason(response).await;
            return if status.is_client_error() {
                Step::Pause(format!("AutoPaused: {reason}"))
            } else {
                Step::Retry(reason)
            };
        }
    };
    // A page of large documents ends early, so its length does not tell.
    let caught_up = store::next_of(&next) >= visible;
    if !changes.is_empty() {
        let started = std::time::Instant::now();
        let replayed = replay(context, name, &changes).await;
        let millis = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        if let Err(reason) = replayed {
            counts.follow(name, |of| of.failed_writes += 1);
            return Step::Retry(reason);
        }
        counts.follow(name, |of| {
            of.written += changes.len() as u64;
            of.write_millis += millis;
        });
    }
    Step::Replayed {
        next,
        visible,
        caught_up,
    }
}

/// Writes `changes` to the follower index `name` with one `_bulk` that may write to it.
async fn replay(context: &Arc<Context>, name: &str, changes: &[Change]) -> Result<(), String> {
    let mut lines = String::new();
    for change in changes {
        let action = if change.source.is_some() {
            "index"
        } else {
            "delete"
        };
        let mut metadata = json!({"_index": name, "_id": change.id});
        if let Some(routing) = &change.routing {
            metadata["routing"] = routing.as_str().into();
        }
        lines.push_str(&json!({action: metadata}).to_string());
        lines.push('\n');
        if let Some(source) = &change.source {
            lines.push_str(&source_line(source));
        }
    }
    let mut request = Request::new(Body::from(lines));
    *request.method_mut() = Method::POST;
    *request.uri_mut() = "/_bulk".parse().unwrap_or_default();
    let headers = request.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson"),
    );
    headers.insert(REPLAY, HeaderValue::from_static("true"));
    let response = crate::cluster::bulk::run(context, request).await;
    let ok = response.status().is_success();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .map_err(|err| err.to_string())?;
    let answer: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if !ok {
        return Err(answer.to_string());
    }
    let failure = answer["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_object()?.values().next())
        // A delete of a document the follower never had answers `not_found` without an error: no failure. An error,
        // even a 404 such as a shard the follower has not started yet, fails the page, so it is read again.
        .find(|item| item["error"].is_object());
    match failure {
        Some(item) => Err(format!("replaying into [{name}] failed: {}", item["error"])),
        None => Ok(()),
    }
}

/// Stores what `step` led to for `follower`, unless the API changed it meanwhile, and publishes it.
async fn record(
    context: &Arc<Context>,
    name: &str,
    follower: &Follower,
    step: Step,
) -> Result<(), String> {
    let _metadata = context.cluster.lock_metadata().await;
    let dir = &context.node.data_dir;
    let mut followers = store::load(dir).map_err(|err| err.to_string())?;
    let Some(current) = followers.get_mut(name) else {
        return Ok(());
    };
    if current.generation != follower.generation || current.cursor != follower.cursor {
        return Ok(());
    }
    if step == Step::Gone {
        followers.remove(name);
        store::save(dir, &followers).map_err(|err| err.to_string())?;
        return crate::cluster::sync::publish(&context.cluster, &context.engine, &context.node)
            .await
            .map(|_| ());
    }
    let before = current.clone();
    apply(current, step);
    if *current == before {
        return Ok(());
    }
    store::save(dir, &followers).map_err(|err| err.to_string())?;
    crate::cluster::sync::publish(&context.cluster, &context.engine, &context.node)
        .await
        .map(|_| ())
}

/// `follower` after `step`.
fn apply(follower: &mut Follower, step: Step) {
    match step {
        Step::Replayed {
            next,
            visible,
            caught_up,
        } => {
            follower.cursor = Some(next);
            follower.leader_visible = visible;
            if caught_up {
                follower.status = Status::Syncing;
            }
        }
        Step::Expired => {
            follower.cursor = None;
            follower.status = Status::Bootstrapping;
        }
        Step::Pause(reason) => {
            follower.status = Status::Paused;
            follower.reason = reason;
        }
        Step::Retry(_) | Step::Gone => {}
    }
}

/// The reason of an error response.
pub(crate) async fn reason(response: axum::response::Response) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap_or_default();
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    body["error"]["reason"].as_str().map_or_else(
        || String::from_utf8_lossy(&bytes).into_owned(),
        str::to_owned,
    )
}

#[cfg(test)]
mod tests;
