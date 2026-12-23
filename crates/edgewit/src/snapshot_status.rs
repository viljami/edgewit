//! `GET /_snapshot/{repository}/{snapshot}/_status` (ADR 0065): each snapshot's shards, with what each added to the
//! repository (`incremental`) and holds in all (`total`), as OpenSearch reports them. `_snapshot/_status` and
//! `_snapshot/{repository}/_status` list the snapshots running now (ADR 0066), whose unwritten shards are `STARTED`.
//! <https://docs.opensearch.org/3.10/api-reference/snapshots/get-snapshot-status/>

use std::{collections::BTreeMap, sync::Arc};

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::snapshot::store::Store;
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    snapshot::{
        blobs::Files,
        layout::{self, Info},
    },
};
use serde_json::{Map, Value, json};

use crate::{indices::blocking, params, render};

const ALLOWED: &[&str] = &[
    "cluster_manager_timeout",
    "master_timeout",
    "ignore_unavailable",
];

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
    Path((repository, names)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, ALLOWED)?;
    let pretty = render::is_pretty(&query)?;
    let ignore_unavailable = params::boolean(&query, "ignore_unavailable")?.unwrap_or(false);
    let snapshots = blocking(move || {
        let (_, location) = engine.repositories().get(&repository)?;
        crate::snapshots::find(&engine, &location, &repository, &names, ignore_unavailable)?
            .iter()
            .map(|info| describe(&location, &repository, info))
            .collect::<Result<Vec<Value>, IndexError>>()
    })
    .await?;
    Ok(render::json(&json!({ "snapshots": snapshots }), pretty))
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
