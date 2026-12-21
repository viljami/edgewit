//! Where audit events go (`security.audit.type`, the plugin's `plugins.security.audit.type`), written off the request
//! path from a bounded queue, as the plugin's audit thread pool writes them:
//!
//! - `internal_opensearch`: into the index `security.audit.index` names for the event's day (default
//!   `'security-auditlog-'YYYY.MM.dd`), created with one shard, through this node's own API (the coordinating API in
//!   a cluster), so the audit index is searched like any other;
//! - `debug`: one JSON line per event on standard output;
//! - `log4j`: one JSON line per event in the server log, target `audit`, at `info`.
//!
//! Events that cannot be indexed go to the server log instead, as the plugin's fallback sink takes them.

use std::collections::{BTreeMap, HashSet};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use edgewit_core::date_render;
use edgewit_security::audit::Event;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tower::ServiceExt as _;

/// The queue length (`plugins.security.audit.threadpool.max_queue_len`).
pub const QUEUE: usize = 100_000;

/// Events written at once.
const BATCH: usize = 500;

/// One queued event and when it happened, in epoch milliseconds.
pub struct Record {
    pub millis: i64,
    pub event: Event,
}

/// Where events are written.
pub enum Target {
    Debug,
    Log4j,
    /// An index per day of `pattern` (a Joda pattern), written through `api`.
    Index {
        pattern: String,
        api: Router,
    },
}

/// Starts the writer of `target` and returns its queue.
#[must_use]
pub fn spawn(target: Target) -> mpsc::Sender<Record> {
    let (send, receive) = mpsc::channel(QUEUE);
    tokio::spawn(run(target, receive));
    send
}

async fn run(target: Target, mut receive: mpsc::Receiver<Record>) {
    let mut created = HashSet::new();
    let mut batch = Vec::with_capacity(BATCH);
    while receive.recv_many(&mut batch, BATCH).await > 0 {
        let records = std::mem::take(&mut batch);
        match &target {
            Target::Debug => {
                for record in records {
                    println!("{}", record.event.into_value());
                }
            }
            Target::Log4j => records.into_iter().for_each(log),
            Target::Index { pattern, api } => {
                let mut by_index: BTreeMap<String, Vec<Value>> = BTreeMap::new();
                for record in records {
                    by_index
                        .entry(index_name(pattern, record.millis))
                        .or_default()
                        .push(record.event.into_value());
                }
                for (index, events) in by_index {
                    if let Err(err) = write(api, &mut created, &index, &events).await {
                        tracing::error!(
                            "cannot write {} audit events to [{index}]: {err}",
                            events.len()
                        );
                        for event in events {
                            tracing::info!(target: "audit", "{event}");
                        }
                    }
                }
            }
        }
    }
}

fn log(record: Record) {
    tracing::info!(target: "audit", "{}", record.event.into_value());
}

/// The index of an event at `millis`: `pattern` as a Joda date pattern in UTC, where `Y` is the year as `y` is, and
/// quoted text is kept as it is.
#[must_use]
pub fn index_name(pattern: &str, millis: i64) -> String {
    let mut quoted = false;
    let java: String = pattern
        .chars()
        .map(|c| {
            if c == '\'' {
                quoted = !quoted;
            }
            if c == 'Y' && !quoted { 'y' } else { c }
        })
        .collect();
    date_render::render(&java, millis)
}

/// Indexes `events` into `index`, creating it first, once per process, with the plugin's settings.
async fn write(
    api: &Router,
    created: &mut HashSet<String>,
    index: &str,
    events: &[Value],
) -> Result<(), String> {
    if !created.contains(index) {
        let settings =
            json!({"settings": {"index.number_of_shards": 1, "index.auto_expand_replicas": "0-1"}});
        let (status, answer) = call(
            api,
            Method::PUT,
            &format!("/{index}"),
            settings.to_string(),
            "application/json",
        )
        .await?;
        let exists = answer["error"]["type"] == "resource_already_exists_exception";
        if !status.is_success() && !exists {
            return Err(reason(&answer));
        }
        created.insert(index.to_owned());
    }
    let action = json!({"index": {"_index": index}}).to_string();
    let mut body = String::new();
    for event in events {
        body.push_str(&action);
        body.push('\n');
        body.push_str(&event.to_string());
        body.push('\n');
    }
    let (status, answer) = call(api, Method::POST, "/_bulk", body, "application/x-ndjson").await?;
    if !status.is_success() {
        return Err(reason(&answer));
    }
    if answer["errors"] == true {
        let first = answer["items"]
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .find_map(|item| item["index"]["error"]["reason"].as_str())
            })
            .unwrap_or("an item failed");
        return Err(first.to_owned());
    }
    Ok(())
}

async fn call(
    api: &Router,
    method: Method,
    path: &str,
    body: String,
    content_type: &str,
) -> Result<(StatusCode, Value), String> {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(body))
        .map_err(|err| err.to_string())?;
    let response = match api.clone().oneshot(request).await {
        Ok(response) => response,
        Err(never) => match never {},
    };
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .map_err(|err| err.to_string())?;
    Ok((
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    ))
}

fn reason(answer: &Value) -> String {
    answer["error"]["reason"]
        .as_str()
        .map_or_else(|| answer.to_string(), str::to_owned)
}

#[cfg(test)]
mod tests;
