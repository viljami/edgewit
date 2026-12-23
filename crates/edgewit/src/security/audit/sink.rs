//! Where audit events go (`security.audit.type`, the plugin's `plugins.security.audit.type`), written off the request
//! path from a bounded queue, as the plugin's audit thread pool writes them:
//!
//! - `internal_opensearch`: into the index `security.audit.index` names for the event's day (default
//!   `'security-auditlog-'YYYY.MM.dd`), created with one shard, through this node's own API (the coordinating API in
//!   a cluster), so the audit index is searched like any other;
//! - `external_opensearch`: into the same daily index of another cluster, over HTTP ([`external`]);
//! - `webhook`: one HTTP request per event ([`webhook`]);
//! - `debug`: one JSON line per event on standard output;
//! - `log4j`: one JSON line per event in the server log, target `audit`, at `info`.
//!
//! `internal_opensearch` waits for a cluster that takes no writes yet, as when the nodes have just started.
//! Events that cannot be written go to the server log instead, as the plugin's fallback sink takes them.

pub mod external;
pub(crate) mod tls;
pub mod webhook;

use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderValue, Method, Request, StatusCode, header},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_core::date_render;
use edgewit_security::audit::Event;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tower::ServiceExt as _;

/// The queue length (`plugins.security.audit.threadpool.max_queue_len`).
pub const QUEUE: usize = 100_000;

/// The settings of an audit index, as the plugin creates it.
const INDEX_SETTINGS: &str =
    r#"{"settings":{"index.number_of_shards":1,"index.auto_expand_replicas":"0-1"}}"#;

/// Events written at once.
const BATCH: usize = 500;

/// How often, and how many times, events wait for a cluster that answers 503.
const WAIT: Duration = Duration::from_secs(1);
const WAITS: usize = 60;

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
    /// An index per day of `pattern` in another cluster.
    External {
        pattern: String,
        external: external::External,
    },
    Webhook(webhook::Webhook),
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
                for (index, events) in by_index(pattern, records) {
                    let written = write_waiting(api, &mut created, &index, &events).await;
                    fall_back(written, &index, events);
                }
            }
            Target::External { pattern, external } => {
                for (index, events) in by_index(pattern, records) {
                    let written = external.write(&index, &events).await;
                    fall_back(written, &index, events);
                }
            }
            Target::Webhook(webhook) => {
                for record in records {
                    let event = record.event.into_value();
                    if let Err(err) = webhook.send(&event).await {
                        tracing::error!("cannot send an audit event: {err}");
                        tracing::info!(target: "audit", "{event}");
                    }
                }
            }
        }
    }
}

/// The events of `records` by the index of their day.
fn by_index(pattern: &str, records: Vec<Record>) -> BTreeMap<String, Vec<Value>> {
    let mut by_index: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for record in records {
        by_index
            .entry(index_name(pattern, record.millis))
            .or_default()
            .push(record.event.into_value());
    }
    by_index
}

/// Puts `events` in the server log when they could not be written to `index`.
fn fall_back(written: Result<(), String>, index: &str, events: Vec<Value>) {
    if let Err(err) = written {
        tracing::error!(
            "cannot write {} audit events to [{index}]: {err}",
            events.len()
        );
        for event in events {
            tracing::info!(target: "audit", "{event}");
        }
    }
}

/// The `Authorization` of `username` and `password`, marked sensitive, when both are set.
fn basic(settings: &crate::config::audit::Audit) -> Option<HeaderValue> {
    let (user, password) = settings.username.as_ref().zip(settings.password.as_ref())?;
    let mut value = HeaderValue::from_str(&format!(
        "Basic {}",
        STANDARD.encode(format!("{user}:{}", password.0))
    ))
    .ok()?;
    value.set_sensitive(true);
    Some(value)
}

/// The `_bulk` body that indexes `events` into `index`.
fn bulk_body(index: &str, events: &[Value]) -> String {
    let action = json!({"index": {"_index": index}}).to_string();
    let mut body = String::new();
    for event in events {
        body.push_str(&action);
        body.push('\n');
        body.push_str(&event.to_string());
        body.push('\n');
    }
    body
}

/// The first item's error of a `_bulk` answer with errors.
fn bulk_error(answer: &Value) -> Option<String> {
    (answer["errors"] == true).then(|| {
        answer["items"]
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .find_map(|item| item["index"]["error"]["reason"].as_str())
            })
            .unwrap_or("an item failed")
            .to_owned()
    })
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

/// [`write`], again each [`WAIT`] while the cluster answers 503: it has no manager, or its state is not recovered.
async fn write_waiting(
    api: &Router,
    created: &mut HashSet<String>,
    index: &str,
    events: &[Value],
) -> Result<(), String> {
    for _ in 0..WAITS {
        match write(api, created, index, events).await {
            Err(Failure::Unavailable(_)) => tokio::time::sleep(WAIT).await,
            written => return written.map_err(Failure::reason),
        }
    }
    write(api, created, index, events)
        .await
        .map_err(Failure::reason)
}

/// Why events were not written.
enum Failure {
    /// The whole request was refused with 503, so nothing was written.
    Unavailable(String),
    Other(String),
}

impl Failure {
    fn of(status: StatusCode, answer: &Value) -> Self {
        let reason = answer["error"]["reason"]
            .as_str()
            .map_or_else(|| answer.to_string(), str::to_owned);
        if status == StatusCode::SERVICE_UNAVAILABLE {
            Self::Unavailable(reason)
        } else {
            Self::Other(reason)
        }
    }

    fn reason(self) -> String {
        match self {
            Self::Unavailable(reason) | Self::Other(reason) => reason,
        }
    }
}

/// Indexes `events` into `index`, creating it first, once per process, with the plugin's settings.
async fn write(
    api: &Router,
    created: &mut HashSet<String>,
    index: &str,
    events: &[Value],
) -> Result<(), Failure> {
    if !created.contains(index) {
        let settings = INDEX_SETTINGS;
        let (status, answer) = call(
            api,
            Method::PUT,
            &format!("/{index}"),
            settings.to_string(),
            "application/json",
        )
        .await
        .map_err(Failure::Other)?;
        let exists = answer["error"]["type"] == "resource_already_exists_exception";
        if !status.is_success() && !exists {
            return Err(Failure::of(status, &answer));
        }
        created.insert(index.to_owned());
    }
    let body = bulk_body(index, events);
    let (status, answer) = call(api, Method::POST, "/_bulk", body, "application/x-ndjson")
        .await
        .map_err(Failure::Other)?;
    if !status.is_success() {
        return Err(Failure::of(status, &answer));
    }
    bulk_error(&answer).map_or(Ok(()), |reason| Err(Failure::Other(reason)))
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
        .extension(crate::guards::Exempt)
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

#[cfg(test)]
mod tests;
