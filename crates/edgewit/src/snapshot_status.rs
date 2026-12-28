//! `GET /_snapshot/{repository}/{snapshot}/_status` (ADR 0065): each snapshot's shards, with what each added to the
//! repository (`incremental`) and holds in all (`total`), as OpenSearch reports them. `_snapshot/_status` and
//! `_snapshot/{repository}/_status` list the snapshots running now (ADR 0066), whose unwritten shards are `STARTED`.
//! <https://docs.opensearch.org/3.10/api-reference/snapshots/get-snapshot-status/>

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::snapshot::store::Store;
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    snapshot::{
        blobs::Files,
        layout::{self, Info},
    },
};
use serde_json::{Map, Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    documented, error::OpenSearchError, indices::blocking, node::Node, params, render,
    state::AppState,
};

const ALLOWED: &[&str] = &[
    "cluster_manager_timeout",
    "master_timeout",
    "ignore_unavailable",
];

/// The cluster setting for how many shards one answer may describe.
pub(crate) const MOST: &str = "snapshot.max_shards_allowed_in_status_api";

/// Refuses to describe `snapshots` of `repository` if they have more shards than `node` allows.
fn check_shards(node: &Node, repository: &str, snapshots: &[Info]) -> Result<(), IndexError> {
    let most = node.settings.value(MOST).parse().unwrap_or(u64::MAX);
    let indices = snapshots.iter().flat_map(|info| info.indices.values());
    let count: u64 = indices.map(|index| u64::from(index.shards)).sum();
    if count <= most {
        return Ok(());
    }
    let reason = format!(
        "[{repository}] Total shard count [{count}] is more than the maximum allowed value of shard count [{most}] for \
         snapshot status request. Try narrowing down the request by using a snapshot list or an index list for a \
         singular snapshot."
    );
    Err(IndexError::of(ErrorKind::CircuitBreakingException, reason)
        .with_metadata("bytes_wanted", "0")
        .with_metadata("bytes_limit", "0")
        .with_metadata("durability", "PERMANENT"))
}

/// Shard counts by stage, and the files the shards hold.
#[derive(Default)]
struct Sum {
    started: u64,
    done: u64,
    failed: u64,
    incremental: Files,
    total: Files,
    time_in_millis: u64,
}

impl Sum {
    fn add(&mut self, other: &Self) {
        self.started += other.started;
        self.done += other.done;
        self.failed += other.failed;
        add_files(&mut self.incremental, other.incremental);
        add_files(&mut self.total, other.total);
        self.time_in_millis = self.time_in_millis.max(other.time_in_millis);
    }

    fn shards_stats(&self) -> Value {
        json!({
            "initializing": 0,
            "started": self.started,
            "finalizing": 0,
            "done": self.done,
            "failed": self.failed,
            "total": self.started + self.done + self.failed,
        })
    }

    fn stats(&self, start: u64) -> Value {
        json!({
            "incremental": files(self.incremental),
            "total": files(self.total),
            "start_time_in_millis": start,
            "time_in_millis": self.time_in_millis,
        })
    }
}

fn add_files(sum: &mut Files, files: Files) {
    sum.file_count += files.file_count;
    sum.size_in_bytes += files.size_in_bytes;
}

fn files(files: Files) -> Value {
    json!({"file_count": files.file_count, "size_in_bytes": files.size_in_bytes})
}

/// Handles `GET /_snapshot/{repository}/{snapshot}/_status`.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing repository or snapshot.
#[utoipa::path(
    get,
    path = "/_snapshot/{repository}/{snapshot}/_status",
    params(
        ("repository" = String, Path, description = "The repository."),
        ("snapshot" = String, Path, description = "A comma list of snapshot names."),
    ),
    responses((status = 200, description = "`snapshots`: each one's shards and files.", content_type = "application/json"))
)]
pub async fn status(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    Path((repository, names)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, ALLOWED)?;
    let pretty = render::is_pretty(&query)?;
    let ignore_unavailable = params::boolean(&query, "ignore_unavailable")?.unwrap_or(false);
    let snapshots = blocking(move || {
        let (_, location) = engine.repositories().get(&repository)?;
        let found =
            crate::snapshots::find(&engine, &location, &repository, &names, ignore_unavailable)?;
        check_shards(&node, &repository, &found)?;
        found
            .iter()
            .map(|info| describe(&location, &repository, info))
            .collect::<Result<Vec<Value>, IndexError>>()
    })
    .await?;
    Ok(render::json(&json!({ "snapshots": snapshots }), pretty))
}

/// Handles `GET /_snapshot/{repository}/{snapshot}/{index}/_status`: only what the snapshot has of some indices
/// (ADR 0401).
///
/// # Errors
///
/// 400 for a bad parameter and for several snapshots, 404 for a missing repository, snapshot or index.
#[utoipa::path(
    get,
    path = "/_snapshot/{repository}/{snapshot}/{index}/_status",
    params(
        ("repository" = String, Path, description = "The repository."),
        ("snapshot" = String, Path, description = "One snapshot."),
        ("index" = String, Path, description = "A comma list of index names, or `_all`."),
    ),
    responses((status = 200, description = "`snapshots`: the shards and files of the indices.", content_type = "application/json"))
)]
pub async fn of_indices(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    Path((repository, snapshot, indices)): Path<(String, String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, ALLOWED)?;
    let pretty = render::is_pretty(&query)?;
    let ignore_unavailable = params::boolean(&query, "ignore_unavailable")?.unwrap_or(false);
    if indices.eq_ignore_ascii_case("_all") {
        return status(
            State(engine),
            State(node),
            Path((repository, snapshot)),
            uri,
            Query(query),
        )
        .await;
    }
    check_single(&repository, &snapshot).map_err(OpenSearchError::from)?;
    let shown = blocking(move || {
        let (_, location) = engine.repositories().get(&repository)?;
        let all = engine.repositories().snapshots(&location, &repository)?;
        let info = all
            .into_iter()
            .find(|info| info.snapshot == snapshot)
            .ok_or_else(|| layout::missing(&repository, &snapshot))?;
        let info = only(info, &indices, ignore_unavailable)
            .map_err(|missing| not_in(&missing, &repository, &snapshot))?;
        check_shards(&node, &repository, std::slice::from_ref(&info))?;
        describe(&location, &repository, &info)
    })
    .await?;
    Ok(render::json(&json!({ "snapshots": [shown] }), pretty))
}

/// Refuses a request for the indices of several snapshots.
fn check_single(repository: &str, snapshot: &str) -> Result<(), IndexError> {
    let what = |kind: &str, given: &str| {
        format!(
            "index list filter is supported only when a single '{kind}' is passed, but found '{kind}' param = [{given}]"
        )
    };
    let mut wrong = Vec::new();
    if repository == "_all" {
        wrong.push(what("repository", "_all"));
    }
    let names: Vec<&str> = snapshot.split(',').collect();
    if snapshot.eq_ignore_ascii_case("_all") {
        wrong.push(what("snapshot", "_all"));
    } else if names.len() > 1 {
        wrong.push(what("snapshot", &format!("[{}]", names.join(", "))));
    }
    if wrong.is_empty() {
        return Ok(());
    }
    Err(IndexError::validations(&wrong))
}

/// `info` with the `indices` alone, a comma list; or those that it does not have, as OpenSearch names them.
fn only(mut info: Info, indices: &str, ignore_unavailable: bool) -> Result<Info, String> {
    let wanted: BTreeSet<&str> = indices.split(',').collect();
    let missing: Vec<&str> = wanted
        .iter()
        .filter(|name| !info.indices.contains_key(**name))
        .copied()
        .collect();
    if !missing.is_empty() && !ignore_unavailable {
        let more = if missing.len() == wanted.len() {
            " and possibly more indices"
        } else {
            ""
        };
        return Err(missing.join(", ") + more);
    }
    info.indices
        .retain(|name, _| wanted.contains(name.as_str()));
    Ok(info)
}

/// OpenSearch's error for indices that a snapshot does not have.
fn not_in(missing: &str, repository: &str, snapshot: &str) -> IndexError {
    let why = format!(
        "indices [{missing}] missing in snapshot [{snapshot}] of repository [{repository}]"
    );
    IndexError {
        resource_type: None,
        ..IndexError::not_found(missing)
    }
    .with_caused_by(IndexError::illegal_argument(why))
}

/// The routes of the status of snapshots.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::GET], routes!(status)))
        .routes(documented(&[Method::GET], routes!(of_indices)))
        .routes(documented(&[Method::GET], routes!(running_in)))
        .routes(documented(&[Method::GET], routes!(running)))
}

/// Handles `GET /_snapshot/{repository}/_status`: the repository's running snapshots.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing repository.
#[utoipa::path(
    get,
    path = "/_snapshot/{repository}/_status",
    params(("repository" = String, Path, description = "The repository.")),
    responses((status = 200, description = "`snapshots`: the running ones.", content_type = "application/json"))
)]
pub async fn running_in(
    State(engine): State<Arc<Engine>>,
    Path(repository): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, ALLOWED)?;
    let pretty = render::is_pretty(&query)?;
    let snapshots = blocking(move || {
        let (_, location) = engine.repositories().get(&repository)?;
        in_progress(&engine, &location, &repository)
    })
    .await?;
    Ok(render::json(&json!({ "snapshots": snapshots }), pretty))
}

/// Handles `GET /_snapshot/_status`: the running snapshots of every repository.
///
/// # Errors
///
/// 400 for a bad parameter.
#[utoipa::path(
    get,
    path = "/_snapshot/_status",
    responses((status = 200, description = "`snapshots`: the running ones.", content_type = "application/json"))
)]
pub async fn running(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, ALLOWED)?;
    let pretty = render::is_pretty(&query)?;
    let snapshots = blocking(move || {
        let mut snapshots = Vec::new();
        for repository in engine.repositories().all()?.into_keys() {
            let (_, location) = engine.repositories().get(&repository)?;
            snapshots.extend(in_progress(&engine, &location, &repository)?);
        }
        Ok(snapshots)
    })
    .await?;
    Ok(render::json(&json!({ "snapshots": snapshots }), pretty))
}

/// The status of each running snapshot in `location`.
fn in_progress(
    engine: &Engine,
    location: &dyn Store,
    repository: &str,
) -> Result<Vec<Value>, IndexError> {
    engine
        .repositories()
        .snapshots(location, repository)?
        .iter()
        .filter(|info| info.in_progress)
        .map(|info| describe(location, repository, info))
        .collect()
}

/// One snapshot's status.
fn describe(location: &dyn Store, repository: &str, info: &Info) -> Result<Value, IndexError> {
    let mut all = Sum::default();
    let mut indices = Map::new();
    for (name, index) in &info.indices {
        let mut sum = Sum::default();
        let mut shards = BTreeMap::new();
        for number in 0..index.shards {
            let (one, stage) = match layout::shard_stats(location, &info.snapshot, name, number)? {
                Some((incremental, total, time_in_millis)) => (
                    Sum {
                        done: 1,
                        incremental,
                        total,
                        time_in_millis,
                        ..Sum::default()
                    },
                    "DONE",
                ),
                None if info.in_progress => (
                    Sum {
                        started: 1,
                        ..Sum::default()
                    },
                    "STARTED",
                ),
                None => (
                    Sum {
                        failed: 1,
                        ..Sum::default()
                    },
                    "FAILURE",
                ),
            };
            sum.add(&one);
            shards.insert(
                number.to_string(),
                json!({"stage": stage, "stats": one.stats(info.start_time_in_millis)}),
            );
        }
        all.add(&sum);
        indices.insert(
            name.clone(),
            json!({
                "shards_stats": sum.shards_stats(),
                "stats": sum.stats(info.start_time_in_millis),
                "shards": shards,
            }),
        );
    }
    all.time_in_millis = info
        .end_time_in_millis
        .saturating_sub(info.start_time_in_millis);
    Ok(json!({
        "snapshot": info.snapshot,
        "repository": repository,
        "uuid": info.uuid,
        "state": info.state(),
        "include_global_state": info.include_global_state,
        "shards_stats": all.shards_stats(),
        "stats": all.stats(info.start_time_in_millis),
        "indices": indices,
    }))
}
