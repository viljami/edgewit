//! Runs snapshot management policies (ADR 0072) and ISM's snapshot action (ADR 0073) through this node's own API, so
//! they take and delete snapshots as a client would: on a single node directly, in a cluster on the manager through
//! the coordinating API.

use std::{fmt::Write as _, sync::Arc, time::Duration};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, header},
};
use edgewit_core::{
    engine::Engine,
    sm::{
        random_suffix,
        run::{Listed, Snapshots, step},
    },
};
use serde_json::Value;
use tower::ServiceExt as _;

/// How often the policies are checked. Schedules have minutes as their unit.
pub const EVERY: Duration = Duration::from_secs(10);

/// The snapshot API of a router: this node's own.
struct Api<'a> {
    router: &'a Router,
}

impl Api<'_> {
    /// Sends a request and reads its JSON answer, or the reason of its error.
    fn call(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let mut request = Request::builder().method(method).uri(path);
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let request = request
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
            .map_err(|err| err.to_string())?;
        let router = self.router.clone();
        tokio::runtime::Handle::current().block_on(async move {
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
        })
    }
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

/// Steps every index an ISM policy manages once at `now` (ADR 0016), with snapshot actions through `api`. Blocking:
/// it waits on the API. Answers a line for each index whose step failed.
pub fn ism_tick(engine: &Engine, api: &Router, now: i64) -> Vec<String> {
    edgewit_core::ism::run::run_all(engine, now, &Api { router: api })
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
