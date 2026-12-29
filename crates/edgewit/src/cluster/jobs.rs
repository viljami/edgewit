//! ISM and rollups in a cluster (ADR 0022). Their API changes metadata, so it runs on the cluster manager, which
//! publishes `ism.json` and `rollups.json` with the catalog. The manager alone runs the jobs: an ISM step changes
//! the catalog as the API does and is published after the run; a rollup reads its source and writes its target
//! over the whole cluster, through [`Gateway`].

use std::{sync::Arc, time::Duration};

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{Method, StatusCode, header},
    response::Response,
};
use edgewit_core::{
    catalog::IndexMeta,
    engine::{Held, peers::Peers},
    error::IndexError,
    ism::rules,
    progress::Progress,
    rollup::run::Document,
};
use serde_json::{Map, Value, json};
use tokio::time::Instant;

use crate::{data_streams, ism::history::Tidier, search::rolled_up, sm_jobs::ism_pause};

use super::{
    replication::block_on,
    route::{Context, run_here},
    shards, sync,
};

/// OpenSearch's reason for refusing a write while no cluster manager is elected.
const NO_MANAGER: &str = "blocked by: [SERVICE_UNAVAILABLE/2/no cluster-manager];";

/// The cluster as the engine's jobs reach it, through this node's coordinating API.
pub struct Gateway {
    pub context: Arc<Context>,
}

impl std::fmt::Debug for Gateway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gateway").finish_non_exhaustive()
    }
}

impl Gateway {
    /// Sends `method path` with `body` through the manager's metadata path, and waits until this node has the change.
    fn send(&self, method: Method, path: &str, body: &[u8]) -> Result<(), IndexError> {
        let mut request = request(path, String::from_utf8_lossy(body).into_owned());
        *request.method_mut() = method;
        block_on(outcome(super::route::metadata_now(&self.context, request)))
            .map(|_| ())
            .map_err(Failure::of_a_write)
    }
}

impl Peers for Gateway {
    fn stats(&self, meta: &IndexMeta) -> Result<Vec<Held>, IndexError> {
        let context = &self.context;
        let stats = block_on(shards::gather(
            &context.cluster,
            Arc::clone(&context.engine),
        ))
        .map_err(|_| std::io::Error::other("the shards' sizes cannot be read"))?;
        let cluster = context.cluster.state();
        let held = |number| {
            let started = cluster
                .copies(&meta.uuid, number)
                .and_then(|copies| copies.primary.clone())
                .and_then(|node| stats.get(&(meta.uuid.clone(), number, node)));
            started.map_or_else(Held::default, |figures| Held {
                docs: figures.docs,
                bytes: figures.bytes,
            })
        };
        Ok((0..meta.settings.number_of_shards).map(held).collect())
    }

    fn aggregate(&self, expr: &str, body: &Value) -> Result<Map<String, Value>, String> {
        let request = request(&format!("/{expr}/_search"), body.to_string());
        let answer = block_on(answer(run_here(&self.context, request)))?;
        Ok(answer
            .get("aggregations")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default())
    }

    fn index(&self, index: &str, docs: Vec<Document>) -> Result<(), String> {
        let mut lines = String::new();
        for doc in docs {
            let mut action = json!({"_index": index, "_id": doc.id});
            if let Some(routing) = doc.routing {
                action["routing"] = json!(routing);
            }
            lines.push_str(&json!({ "index": action }).to_string());
            lines.push('\n');
            lines.push_str(&doc.source.to_string());
            lines.push('\n');
        }
        let answer = self.bulk(lines, true, false)?;
        let failure = answer
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find_map(|item| item.get("index")?.get("error")?.get("reason")?.as_str());
        match failure {
            Some(reason) => Err(format!("indexing into [{index}] failed: {reason}")),
            None => Ok(()),
        }
    }

    fn bulk(&self, body: String, refresh: bool, ingested: bool) -> Result<Value, String> {
        let mut request = request(&format!("/_bulk?refresh={refresh}"), body);
        if ingested {
            super::ingest::mark(request.headers_mut());
        }
        block_on(answer(super::bulk::run(&self.context, request))).map(Value::Object)
    }

    fn create_index(&self, name: &str, body: Vec<u8>, as_is: bool) -> Result<(), String> {
        let mut request = request(
            &format!("/{name}"),
            String::from_utf8_lossy(&body).into_owned(),
        );
        *request.method_mut() = Method::PUT;
        if as_is {
            adopting(&mut request);
        }
        block_on(answer(super::route::metadata_now(&self.context, request))).map(|_| ())
    }

    fn copy(&self, source: &str, target: &str, progress: &Progress) -> Result<(), IndexError> {
        block_on(super::resize::copy(
            &self.context,
            (source, target),
            progress,
        ))
    }

    fn delete_index(&self, name: &str) -> Result<(), IndexError> {
        self.send(Method::DELETE, &format!("/{name}"), &[])
    }

    fn adopt_stream(&self, name: &str, body: Vec<u8>) -> Result<(), String> {
        let mut request = request(
            &format!("/_data_stream/{name}"),
            String::from_utf8_lossy(&body).into_owned(),
        );
        *request.method_mut() = Method::PUT;
        adopting(&mut request);
        block_on(answer(super::route::metadata_now(&self.context, request))).map(|_| ())
    }

    fn put_mapping(&self, name: &str, body: Vec<u8>) -> Result<(), IndexError> {
        self.send(Method::PUT, &format!("/{name}/_mapping"), &body)
    }

    fn put_settings(&self, name: &str, body: Vec<u8>) -> Result<(), IndexError> {
        self.send(Method::PUT, &format!("/{name}/_settings"), &body)
    }

    fn put_files(&self, files: &[(String, String)]) -> Result<(), String> {
        block_on(super::global::send(&self.context, files))
    }

    fn all_have(&self, since: (u64, u64)) -> bool {
        self.context.cluster.state().all_have(since)
    }

    fn change(&self, change: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        let context = &self.context;
        let _metadata = block_on(context.cluster.lock_metadata());
        change()?;
        block_on(sync::publish(
            &context.cluster,
            &context.engine,
            &context.node,
        ))
        .map(|_| ())
    }
}

/// Marks `request` as one of a restore or a resize.
fn adopting(request: &mut Request) {
    let value = header::HeaderValue::from_static("true");
    request.headers_mut().insert(data_streams::ADOPT, value);
}

pub(super) fn request(uri: &str, body: String) -> Request {
    let mut request = Request::new(Body::from(body));
    *request.method_mut() = Method::POST;
    *request.uri_mut() = uri.parse().unwrap_or_default();
    request.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    request
}

/// Why a request to the cluster failed.
#[derive(Debug)]
struct Failure {
    status: StatusCode,
    reason: String,
}

impl Failure {
    /// The failure of a write that needed the request: its own fault when the request was refused, else a 503, which
    /// clients answer by sending the write again.
    fn of_a_write(self) -> IndexError {
        // The manager's 429 passes as well.
        if self.status.is_client_error() && self.status != StatusCode::TOO_MANY_REQUESTS {
            return IndexError::illegal_argument(self.reason);
        }
        IndexError {
            reason: self.reason,
            ..IndexError::recovering()
        }
    }
}

/// The JSON object a response holds, or its error's reason.
pub(super) async fn answer(
    response: impl Future<Output = Response>,
) -> Result<Map<String, Value>, String> {
    outcome(response).await.map_err(|failure| failure.reason)
}

/// The JSON object a response holds, or why it failed.
async fn outcome(response: impl Future<Output = Response>) -> Result<Map<String, Value>, Failure> {
    let response = response.await;
    let status = response.status();
    let failure = |reason| Failure { status, reason };
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .map_err(|err| failure(err.to_string()))?;
    let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(&bytes) else {
        return Err(failure(String::from_utf8_lossy(&bytes).into_owned()));
    };
    if status.is_success() {
        return Ok(object);
    }
    let error = object.get("error");
    let field = |name| {
        error
            .and_then(|error| error.get(name))
            .and_then(Value::as_str)
    };
    let reason = if field("type") == Some("cluster_manager_not_discovered_exception") {
        NO_MANAGER.to_owned()
    } else {
        field("reason").map_or_else(|| Value::Object(object.clone()).to_string(), str::to_owned)
    };
    Err(failure(reason))
}

/// Runs the due rollup jobs every second and ISM every `ism_every` or as often as [`ism_pause`] says, while this node is the cluster manager, and
/// publishes what they changed. Both wait while the cluster is read-only (ADR 0133). ISM's snapshots and force
/// merges go through the coordinating API `api`.
pub async fn run(context: Arc<Context>, api: axum::Router, ism_every: Duration) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_ism = Instant::now();
    let merges = Arc::default();
    let mut history = Tidier::default();
    loop {
        tick.tick().await;
        if !context.cluster.is_leader() {
            continue;
        }
        if context.node.settings.guards().blocked() {
            continue;
        }
        let engine = Arc::clone(&context.engine);
        let now_ms = edgewit_core::search::now();
        history.tidy(&api, &engine, now_ms).await;
        // Without the metadata lock: a rollup writes to other nodes, which may wait until this one has followed the
        // cluster state.
        if context.node.settings.is_on(rolled_up::JOBS) {
            join(tokio::task::spawn_blocking(move || {
                engine.run_rollups(now_ms);
            }))
            .await;
        }
        let pause = ism_pause(&context.node, ism_every);
        if last_ism.elapsed() < pause || !context.cluster.is_leader() {
            continue;
        }
        last_ism = Instant::now();
        if !context.node.settings.is_on(rules::ENABLED) {
            continue;
        }
        // It takes the metadata lock itself, once its snapshots are taken.
        let (nodes, router, merges) = (Arc::clone(&context), api.clone(), Arc::clone(&merges));
        let failures = join(tokio::task::spawn_blocking(move || {
            let storage = || block_on(super::disk::storage(&nodes));
            let now = edgewit_core::search::now();
            crate::sm_jobs::ism_tick(&nodes.engine, &nodes.node, &router, &merges, &storage, now)
        }))
        .await;
        for failure in failures {
            tracing::warn!("ISM: {failure}");
        }
    }
}

/// What the blocking `task` returned; its panic goes on here.
async fn join<T>(task: tokio::task::JoinHandle<T>) -> T {
    match task.await {
        Ok(result) => result,
        Err(failed) => crate::shutdown::resume(failed).await,
    }
}

/// Runs the snapshot management policies while this node is the cluster manager (ADR 0072), through the coordinating
/// API `api`, and publishes what changed.
pub async fn run_sm(context: Arc<Context>, api: axum::Router) {
    let mut every = tokio::time::interval(crate::sm_jobs::EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        if !context.cluster.is_leader() {
            continue;
        }
        let (engine, router) = (Arc::clone(&context.engine), api.clone());
        let now_ms = edgewit_core::search::now();
        let changed = match tokio::task::spawn_blocking(move || {
            crate::sm_jobs::tick(&engine, &router, now_ms)
        })
        .await
        {
            Ok(changed) => changed,
            Err(failed) => crate::shutdown::resume(failed).await,
        };
        if changed {
            let _metadata = context.cluster.lock_metadata().await;
            if let Err(reason) =
                sync::publish(&context.cluster, &context.engine, &context.node).await
            {
                tracing::warn!("publishing what snapshot management changed failed: {reason}");
            }
        }
    }
}
