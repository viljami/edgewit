//! `GET /_remotestore/metadata/{index}[/{shard}]` (ADR 0470): what the repositories hold of each shard of a
//! remote-backed index. The node that is asked reads it there, so it answers also for a shard whose node is lost.

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    error::{ErrorKind, IndexError},
    remote::Manifest,
};
use serde_json::{Map, Value, json};

use crate::{indices::blocking, params, render};

/// How many commits and parts of the log are shown, the newest.
const NEWEST: usize = 5;

const NOT_REMOTE: &str = "Remote store not enabled for index";

type Params = Query<Vec<(String, String)>>;

/// Handles `GET /_remotestore/metadata/{index}`.
///
/// # Errors
///
/// 400 for a parameter or a closed index, 404 for a missing index.
#[utoipa::path(
    get,
    path = "/_remotestore/metadata/{index}",
    params(("index" = String, Path, description = "An index, an alias or a `*` pattern.")),
    responses((status = 200, description = "What the repositories hold of each shard.", content_type = "application/json"))
)]
pub async fn index(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    respond(engine, index, None, (&uri, &query)).await
}

/// Handles `GET /_remotestore/metadata/{index}/{shard}`.
///
/// # Errors
///
/// As [`index`], and 400 for a shard that is no number.
#[utoipa::path(
    get,
    path = "/_remotestore/metadata/{index}/{shard}",
    params(
        ("index" = String, Path, description = "An index, an alias or a `*` pattern."),
        ("shard" = String, Path, description = "A shard number.")
    ),
    responses((status = 200, description = "What the repositories hold of the shard.", content_type = "application/json"))
)]
pub async fn shard(
    State(engine): State<Arc<Engine>>,
    Path((index, shard)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    respond(engine, index, Some(shard), (&uri, &query)).await
}

async fn respond(
    engine: Arc<Engine>,
    expr: String,
    shard: Option<String>,
    (uri, query): (&Uri, &[(String, String)]),
) -> Result<Response, Response> {
    params::check(uri, query, &[])?;
    let pretty = render::is_pretty(query)?;
    let answer = blocking(move || read(&engine, &expr, shard.as_deref())).await?;
    Ok(render::json(&answer, pretty))
}

/// OpenSearch's answer for the indices of `expr` and their shard `shard`, or all of them.
fn read(engine: &Engine, expr: &str, shard: Option<&str>) -> Result<Value, IndexError> {
    let catalog = engine.catalog();
    // OpenSearch takes a list for one name.
    if expr.contains(',') {
        return Err(IndexError::not_found(expr));
    }
    let metas: Vec<IndexMeta> = catalog
        .resolve(expr)?
        .iter()
        .filter_map(|name| catalog.get(name))
        .collect();
    let is_pattern = expr.contains('*') || expr == "_all";
    if let Some(meta) = metas.iter().find(|meta| meta.closed && !is_pattern) {
        return Err(IndexError::closed(&meta.name, &meta.uuid));
    }
    let (mut total, mut failed) = (0, 0);
    let (mut indices, mut failures) = (Map::new(), Vec::new());
    for meta in metas.iter().filter(|meta| !meta.closed) {
        let numbers: Vec<i32> = match shard {
            Some(text) => vec![text.parse().map_err(|_| IndexError::number_format(text))?],
            None => (0..meta.settings.number_of_shards)
                .filter_map(|number| number.try_into().ok())
                .collect(),
        };
        let mut shards = Map::new();
        let mut told: Vec<String> = Vec::new();
        for number in numbers {
            total += 1;
            match one(engine, meta, number) {
                Ok(shown) => {
                    shards.insert(number.to_string(), json!([shown]));
                }
                Err(err) => {
                    failed += 1;
                    // Of several shards that fail for the same reason OpenSearch names the first.
                    if !told.contains(&err.reason) {
                        failures.push(failure(meta, number, &err));
                        told.push(err.reason);
                    }
                }
            }
        }
        if !shards.is_empty() {
            indices.insert(meta.name.clone(), json!({ "shards": shards }));
        }
    }
    let mut counts = json!({"total": total, "successful": total - failed, "failed": failed});
    if !failures.is_empty() {
        counts["failures"] = failures.into();
    }
    Ok(json!({"_shards": counts, "indices": indices}))
}

fn failure(meta: &IndexMeta, number: i32, err: &IndexError) -> Value {
    json!({
        "shard": number,
        "index": meta.name,
        "status": "INTERNAL_SERVER_ERROR",
        "reason": {"type": err.kind.as_str(), "reason": err.reason},
    })
}

/// What the repositories hold of shard `number` of `meta`: nothing for one that the index has not.
fn one(engine: &Engine, meta: &IndexMeta, number: i32) -> Result<Value, IndexError> {
    let mut shown = json!({
        "index": meta.name,
        "shard": number,
        "available_segment_metadata_files": {},
        "available_translog_metadata_files": {},
    });
    let shard = u32::try_from(number).unwrap_or(u32::MAX);
    let Some((segments, log)) = engine.remote_places(meta, shard)? else {
        return Err(IndexError::of(ErrorKind::IllegalStateException, NOT_REMOTE));
    };
    let commits = segments.all()?;
    for commit in commits.iter().rev().take(NEWEST) {
        let name = format!("{}-{}", commit.term, commit.seq_no);
        shown["available_segment_metadata_files"][name] = describe(commit);
    }
    let Some(newest) = commits.last() else {
        return Ok(shown);
    };
    shown["latest_segment_metadata_filename"] = json!(format!("{}-{}", newest.term, newest.seq_no));
    let parts = log.parts(newest.term)?;
    for (first, last) in parts.iter().rev().take(NEWEST) {
        shown["available_translog_metadata_files"][format!("{}/{first}-{last}", newest.term)] =
            json!({"primary_term": newest.term, "min_seq_no": first, "max_seq_no": last});
    }
    if let Some((first, last)) = parts.last() {
        shown["latest_translog_metadata_filename"] =
            json!(format!("{}/{first}-{last}", newest.term));
    }
    Ok(shown)
}

/// The files of a commit, and what a copy that has it holds.
fn describe(commit: &Manifest) -> Value {
    let files: Map<String, Value> = commit
        .files
        .iter()
        .map(|file| {
            let name = format!("{}-{}", file.term, file.name);
            (
                name,
                json!({"original_name": file.name, "length": file.size}),
            )
        })
        .collect();
    let length: u64 = commit.files.iter().map(|file| file.size).sum();
    json!({
        "files": files,
        "replication_checkpoint": {
            "primary_term": commit.term,
            "next_seq_no": commit.seq_no,
            "length": length,
        },
    })
}
