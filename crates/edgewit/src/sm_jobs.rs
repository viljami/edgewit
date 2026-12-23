//! Runs snapshot management policies (ADR 0072) and ISM's snapshot and force merge actions (ADR 0073, 0152) through
//! this node's own API, so they work as a client's requests would: on a single node directly, in a cluster on the manager through
//! the coordinating API.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, header},
};
use edgewit_core::{
    engine::Engine,
    ism::{
        budget::{Disks, Storage},
        force_merge::{Merge, Merges},
    },
    sm::{
        random_suffix,
        run::{Listed, Snapshots, step},
    },
};
use serde_json::Value;
use tower::ServiceExt as _;

/// How often the policies are checked. Schedules have minutes as their unit.
pub const EVERY: Duration = Duration::from_secs(10);

/// The API of a router: this node's own.
struct Api<'a> {
    router: &'a Router,
}

/// The force merges ISM started from this node, by index: running, or how they ended until ISM has asked.
#[derive(Debug, Default)]
pub struct ForceMerges(Mutex<BTreeMap<String, Merge>>);

impl ForceMerges {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Merge>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What ISM needs from this node.
struct IsmApi<'a> {
    api: Api<'a>,
    merges: &'a Arc<ForceMerges>,
    storage: &'a ReadStorage<'a>,
}

/// Reads what the indices take on every disk.
pub type ReadStorage<'a> = dyn Fn() -> Result<Vec<Storage>, String> + 'a;

impl Disks for IsmApi<'_> {
    fn storage(&self) -> Result<Vec<Storage>, String> {
        (self.storage)()
    }
}

/// What the indices of `engine` take on the disk under `data_dir`, that of a single node.
#[must_use]
pub fn local_storage(engine: &Engine, data_dir: &Path) -> Storage {
    let disk = crate::cluster::disk::usage(data_dir);
    Storage {
        disk: disk.map(|disk| (disk.total, disk.free)),
        indices: engine.sizes(),
    }
}

impl Merges for IsmApi<'_> {
    fn merge(&self, name: &str, max_segments: u32) -> Merge {
        let mut merges = self.merges.lock();
        match merges.get(name) {
            Some(Merge::Running) => return Merge::Running,
            Some(_) => return merges.remove(name).unwrap_or(Merge::Done),
            None => merges.insert(name.to_owned(), Merge::Running),
        };
        let (merges, router) = (Arc::clone(self.merges), self.api.router.clone());
        let name = name.to_owned();
        tokio::spawn(async move {
            let path = format!(
                "/{}/_forcemerge?max_num_segments={max_segments}",
                encode(&name)
            );
            let ended = match send(router, Method::POST, &path, None).await {
                Ok(answer) => outcome(&answer),
                Err(reason) => Merge::Failed(reason),
            };
            merges.lock().insert(name, ended);
        });
        Merge::Running
    }
}

/// How the `_forcemerge` that gave `answer` ended: done when no copy of a shard failed.
fn outcome(answer: &Value) -> Merge {
    let shards = &answer["_shards"];
    if shards["failed"].as_u64() == Some(0) {
        return Merge::Done;
    }
    Merge::Failed(
        shards["failures"][0]["reason"]["reason"]
            .as_str()
            .map_or_else(|| shards.to_string(), str::to_owned),
    )
}

impl Snapshots for IsmApi<'_> {
    fn create(&self, repository: &str, name: &str, body: &Value) -> Result<(), String> {
        self.api.create(repository, name, body)
    }

    fn list(&self, repository: &str) -> Result<Vec<Listed>, String> {
        self.api.list(repository)
    }

    fn delete(&self, repository: &str, names: &[String]) -> Result<(), String> {
        self.api.delete(repository, names)
    }
}

impl Api<'_> {
    /// Sends a request and reads its JSON answer, or the reason of its error.
    fn call(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
        tokio::runtime::Handle::current().block_on(send(self.router.clone(), method, path, body))
    }
}

/// Sends a request to `router` and reads its JSON answer, or the reason of its error.
async fn send(
    router: Router,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> Result<Value, String> {
    let mut request = Request::builder().method(method).uri(path);
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    let request = request
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .map_err(|err| err.to_string())?;
    let response = match router.oneshot(request).await {
        Ok(response) => response,
        Err(never) => match never {},
    };
    let ok = response.status().is_success();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .map_err(|err| err.to_string())?;
    let answer: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if ok {
        return Ok(answer);
    }
    Err(answer["error"]["reason"].as_str().map_or_else(
        || String::from_utf8_lossy(&bytes).into_owned(),
        str::to_owned,
    ))
}

impl Snapshots for Api<'_> {
    fn create(&self, repository: &str, name: &str, body: &Value) -> Result<(), String> {
        let path = format!(
            "/_snapshot/{}/{}?wait_for_completion=false",
            encode(repository),
            encode(name)
        );
        self.call(Method::PUT, &path, Some(body)).map(|_| ())
    }

    fn list(&self, repository: &str) -> Result<Vec<Listed>, String> {
        let answer = self.call(
            Method::GET,
            &format!("/_snapshot/{}/_all", encode(repository)),
            None,
        )?;
        Ok(answer["snapshots"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|snapshot| Listed {
                name: snapshot["snapshot"].as_str().unwrap_or_default().to_owned(),
                state: snapshot["state"].as_str().unwrap_or_default().to_owned(),
                start_ms: snapshot["start_time_in_millis"].as_i64().unwrap_or(0),
                policy: snapshot["metadata"]["sm_policy"]
                    .as_str()
                    .map(str::to_owned),
            })
            .collect())
    }

    fn delete(&self, repository: &str, names: &[String]) -> Result<(), String> {
        let names: Vec<String> = names.iter().map(|name| encode(name)).collect();
        let path = format!("/_snapshot/{}/{}", encode(repository), names.join(","));
        self.call(Method::DELETE, &path, None).map(|_| ())
    }
}

/// A path segment, percent-encoded but for unreserved characters and `:`.
pub(crate) fn encode(segment: &str) -> String {
    segment.bytes().fold(String::new(), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b':') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
        out
    })
}

/// Takes one step of every policy at `now` through `api`, and keeps what changed. Blocking: it waits on the API.
/// Answers whether a policy's metadata changed.
pub fn tick(engine: &Engine, api: &Router, now: i64) -> bool {
    let Ok(entries) = engine.sm().list() else {
        return false;
    };
    let api = Api { router: api };
    let mut changed = false;
    for entry in entries {
        let random =
            random_suffix().unwrap_or_else(|_| format!("{:08}", now.rem_euclid(100_000_000)));
        let meta = step(&entry, now, &api, &random);
        if meta != entry.meta {
            changed = true;
            if let Err(err) = engine.sm().set_meta(&entry.policy.name, entry.seq_no, meta) {
                tracing::warn!(
                    "snapshot management: cannot save policy [{}]: {}",
                    entry.policy.name,
                    err.reason
                );
            }
        }
    }
    changed
}

/// Steps every index an ISM policy manages once at `now` (ADR 0016), with snapshots and force merges through `api`;
/// `merges` keeps the force merges from one run to the next, and `storage` tells how full the disks are. Blocking: it waits on the API. Answers a line for each
/// index whose step failed.
pub fn ism_tick(
    engine: &Engine,
    api: &Router,
    merges: &Arc<ForceMerges>,
    storage: &ReadStorage<'_>,
    now: i64,
) -> Vec<String> {
    let api = Api { router: api };
    edgewit_core::ism::run::run_all(
        engine,
        now,
        &IsmApi {
            api,
            merges,
            storage,
        },
    )
}

/// Runs the policies of a single node every [`EVERY`].
pub async fn scheduler(engine: Arc<Engine>, api: Router) {
    let mut every = tokio::time::interval(EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        let (engine, api) = (Arc::clone(&engine), api.clone());
        let now = edgewit_core::search::now();
        if let Err(panicked) = tokio::task::spawn_blocking(move || tick(&engine, &api, now)).await {
            std::panic::resume_unwind(panicked.into_panic());
        }
    }
}
