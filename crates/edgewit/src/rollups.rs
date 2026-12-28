//! OpenSearch's index rollup job API, `_plugins/_rollup/jobs` (ADR 0013): create, get, list, delete, start, stop and
//! explain. Jobs run in the background (`main`'s rollup scheduler).
//! <https://docs.opensearch.org/3.10/im-plugin/index-rollups/rollup-api/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    rollup::Job,
    search::now,
};
use serde_json::{Map, Value, json};

use crate::{
    error::OpenSearchError,
    indices::blocking,
    ism::teams::Keeper,
    params,
    plugin_list::{PARAMS, Wanted, named},
    render,
};

/// Checks the parameters, runs `call` off the runtime threads and renders its answer.
pub(crate) async fn answer(
    uri: &Uri,
    query: &[(String, String)],
    allowed: &[&str],
    call: impl FnOnce() -> Result<Value, IndexError> + Send + 'static,
) -> Result<Response, Response> {
    params::check(uri, query, allowed)?;
    let pretty = render::is_pretty(query)?;
    let body = blocking(call).await?;
    Ok(render::json(&body, pretty))
}

/// Refuses the job `id` of another team. One that is not there is for the caller to refuse.
fn check_use(engine: &Engine, keeper: &Keeper, id: &str) -> Result<(), IndexError> {
    match engine.rollups().get(id) {
        Ok(entry) => keeper.check_use("rollup", id, entry.job.owners.as_deref()),
        Err(error) if error.kind == ErrorKind::StatusException => Ok(()),
        Err(error) => Err(error),
    }
}

/// Handles `PUT /_plugins/_rollup/jobs/{id}`: creates a job, or with `if_seq_no` and `if_primary_term` replaces it.
///
/// # Errors
///
/// 400 for a refused job or a change of what a job may not change, 404 for a missing job to replace, 409 when the id
/// exists or another version than the one asked for.
#[utoipa::path(
    put,
    path = "/_plugins/_rollup/jobs/{id}",
    params(
        ("id" = String, Path, description = "The job id."),
        ("if_seq_no" = Option<i64>, Query, description = "The `_seq_no` of the version to replace."),
        ("if_primary_term" = Option<i64>, Query, description = "The `_primary_term` of the version to replace.")
    ),
    responses(
        (status = 200, description = "The job was replaced.", content_type = "application/json"),
        (status = 201, description = "The job was created.", content_type = "application/json"),
        (status = 400, description = "A refused job."),
        (status = 404, description = "No such job to replace."),
        (status = 409, description = "A job with this id exists, or another version of it."),
    )
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["if_seq_no", "if_primary_term"])?;
    let pretty = render::is_pretty(&query)?;
    let seq_no = params::long(&query, "if_seq_no")?;
    let version = seq_no.zip(params::long(&query, "if_primary_term")?);
    let mut job = Job::parse(&id, &body, now()).map_err(OpenSearchError::from)?;
    job.owners = keeper.owners();
    let entry = blocking(move || {
        keeper.check()?;
        if let Some(since) = job.since() {
            engine.check_since("a rollup job like this one", since)?;
        }
        match version {
            Some(version) => {
                check_use(&engine, &keeper, &job.id)?;
                engine.rollups().replace(job, version, now())
            }
            None => engine.rollups().create(job, now()),
        }
    });
    let mut response = render::json(&entry.await?.render(), pretty);
    if version.is_none() {
        *response.status_mut() = StatusCode::CREATED;
    }
    Ok(response)
}

/// Handles `GET /_plugins/_rollup/jobs/{id}`.
///
/// # Errors
///
/// 404 `status_exception` for a missing job.
#[utoipa::path(
    get,
    path = "/_plugins/_rollup/jobs/{id}",
    params(("id" = String, Path, description = "The job id.")),
    responses((status = 200, description = "The job.", content_type = "application/json"))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &[], move || {
        check_use(&engine, &keeper, &id)?;
        engine.rollups().get(&id).map(|entry| entry.render())
    })
    .await
}

/// Handles `GET /_plugins/_rollup/jobs`: the jobs whose ids contain `search`, sorted and in pages.
///
/// # Errors
///
/// 400 for a parameter that cannot be used.
#[utoipa::path(
    get,
    path = "/_plugins/_rollup/jobs",
    params(
        ("search" = Option<String>, Query, description = "What the ids contain, with `*` wildcards."),
        ("from" = Option<i32>, Query, description = "How many to pass over."),
        ("size" = Option<i32>, Query, description = "How many to show, 20 by default."),
        ("sortField" = Option<String>, Query, description = "The field to sort by, such as `rollup.last_updated_time`."),
        ("sortDirection" = Option<String>, Query, description = "`asc` or `desc`.")
    ),
    responses((status = 200, description = "`total_rollups` and `rollups`.", content_type = "application/json"))
)]
pub async fn list(
    State(engine): State<Arc<Engine>>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let wanted = Wanted::read(&query, "rollup.rollup_id.keyword")?;
    let jobs = blocking(move || engine.rollups().list()).await?;
    let shown = jobs
        .iter()
        .filter(|entry| keeper.may_use(entry.job.owners.as_deref()))
        .map(|entry| (entry.job.id.clone(), entry.render()));
    let (total, page) = wanted.of(shown.collect())?;
    let answer = json!({"total_rollups": total, "rollups": page});
    Ok(render::json(&answer, pretty))
}

/// Handles `DELETE /_plugins/_rollup/jobs/{id}`. The target index and its documents stay, as in OpenSearch.
///
/// # Errors
///
/// 404 `status_exception` for a missing job.
#[utoipa::path(
    delete,
    path = "/_plugins/_rollup/jobs/{id}",
    params(("id" = String, Path, description = "The job id.")),
    responses((status = 200, description = "The job was deleted.", content_type = "application/json"))
)]
pub async fn delete(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &["refresh"], move || {
        check_use(&engine, &keeper, &id)?;
        let entry = engine.rollups().delete(&id)?;
        Ok(json!({
            "_index": ".opendistro-ism-config",
            "_id": entry.job.id,
            "_version": entry.version,
            "result": "deleted",
            "forced_refresh": true,
            "_shards": {"total": 2, "successful": 1, "failed": 0},
            "_seq_no": entry.seq_no,
            "_primary_term": 1,
        }))
    })
    .await
}

/// Handles `POST /_plugins/_rollup/jobs/{id}/_start`: enables the job; it runs at its next scheduled time.
///
/// # Errors
///
/// 404 `status_exception` for a missing job.
#[utoipa::path(
    post,
    path = "/_plugins/_rollup/jobs/{id}/_start",
    params(("id" = String, Path, description = "The job id.")),
    responses((status = 200, description = "The job is enabled.", content_type = "application/json"))
)]
pub async fn start(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &[], move || {
        check_use(&engine, &keeper, &id)?;
        engine.rollups().set_enabled(&id, true, now())?;
        Ok(json!({"acknowledged": true}))
    })
    .await
}

/// Handles `POST /_plugins/_rollup/jobs/{id}/_stop`: disables the job.
///
/// # Errors
///
/// 404 `status_exception` for a missing job.
#[utoipa::path(
    post,
    path = "/_plugins/_rollup/jobs/{id}/_stop",
    params(("id" = String, Path, description = "The job id.")),
    responses((status = 200, description = "The job is disabled.", content_type = "application/json"))
)]
pub async fn stop(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &[], move || {
        check_use(&engine, &keeper, &id)?;
        engine.rollups().set_enabled(&id, false, now())?;
        Ok(json!({"acknowledged": true}))
    })
    .await
}

/// Handles `GET /_plugins/_rollup/jobs/{ids}/_explain`: how far jobs are, by their ids. `null` for one that is not
/// there.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_rollup/jobs/{id}/_explain",
    params(("id" = String, Path, description = "The job ids, separated by commas, with `*` wildcards.")),
    responses((status = 200, description = "Each job's state.", content_type = "application/json"))
)]
pub async fn explain(
    State(engine): State<Arc<Engine>>,
    Path(ids): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &[], move || {
        let mut jobs = engine.rollups().list()?;
        jobs.retain(|entry| keeper.may_use(entry.job.owners.as_deref()));
        let (found, plain) = named(&ids, jobs.iter().map(|entry| &entry.job.id));
        let mut out: Map<String, Value> =
            plain.into_iter().map(|name| (name, Value::Null)).collect();
        for entry in jobs.iter().filter(|entry| found.contains(&&entry.job.id)) {
            out.insert(entry.job.id.clone(), entry.explain());
        }
        Ok(Value::Object(out))
    })
    .await
}
