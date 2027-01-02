//! What OpenSearch Dashboards saves of its Observability (ADR 0398): notebooks, panels, queries and charts, at
//! `_plugins/_observability/object`, as OpenSearch's plugin answers it. They are documents of the index
//! `.opensearch-observability`. Here is the API; [`shape`] reads the objects, [`asked`] what a list wants, [`access`]
//! who sees what, [`store`] is the index and [`counts`] what the node counts.

mod access;
mod asked;
pub mod counts;
pub mod settings;
mod shape;
mod store;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::search::now;
use edgewit_notifications::Refusal;
use serde_json::{Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use self::{
    access::{Reader, Rules},
    asked::Asked,
    shape::Given,
    store::{Objects, Saved},
};
use crate::{
    documented, error::OpenSearchError, internal::Failed, params, render, security::Caller,
    state::AppState,
};

type Params = Vec<(String, String)>;

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::GET, Method::POST, Method::DELETE],
            routes!(list, create, delete_many),
        ))
        .routes(documented(
            &[Method::PUT, Method::GET, Method::DELETE],
            routes!(update, get, delete),
        ))
        .routes(documented(&[Method::GET], routes!(stats)))
}

/// An error of the plugin.
fn refused(status: StatusCode, reason: impl Into<String>) -> OpenSearchError {
    OpenSearchError::from(Refusal::status(status.as_u16(), reason.into()))
}

/// An error of a request that was read, and the name that it is counted under.
#[derive(Debug)]
struct Wrong(&'static str, OpenSearchError);

impl From<OpenSearchError> for Wrong {
    fn from(error: OpenSearchError) -> Self {
        Self("opensearch_status", error)
    }
}

impl From<Failed> for Wrong {
    fn from(failed: Failed) -> Self {
        let name = match failed.status {
            409 => "version_conflict_engine",
            400 => "illegal_argument",
            _ => "internal_server_error",
        };
        Self(name, failed.into())
    }
}

/// A request that was read.
struct Ask<'a> {
    state: &'a AppState,
    reader: Reader<'a>,
    objects: Objects,
}

impl<'a> Ask<'a> {
    fn new(
        state: &'a AppState,
        caller: Option<&'a Extension<Caller>>,
        headers: &HeaderMap,
        write: bool,
    ) -> Result<Self, Wrong> {
        let subject = caller.map(|Extension(caller)| caller.0.as_ref());
        let reader = Reader::new(subject, headers, Rules::of(&state.node.settings))?;
        if let Some(layer) = state.node.forwarder.security.get() {
            reader.permit(&layer.security.config(), write)?;
        }
        Ok(Self {
            state,
            reader,
            objects: Objects::of(state)?,
        })
    }

    /// The object `id`, which the user may see.
    async fn one(&self, id: &str) -> Result<Saved, Wrong> {
        let found = self.objects.get(id).await?;
        let found = found.ok_or_else(|| missing(id))?;
        self.check(&found)?;
        Ok(found)
    }

    fn check(&self, saved: &Saved) -> Result<(), Wrong> {
        if self.reader.may_see(saved.tenant(), &saved.access()) {
            return Ok(());
        }
        self.state.node.observability.denied(now());
        let reason = format!("Permission denied for ObservabilityObject {}", saved.id);
        Err(refused(StatusCode::FORBIDDEN, reason).into())
    }

    /// The objects with these ids, all of which the user may see.
    async fn named(&self, ids: &[String]) -> Result<Vec<Saved>, Wrong> {
        if let [id] = ids {
            return Ok(vec![self.one(id).await?]);
        }
        let found = self.objects.get_all(ids).await?;
        let lost: Vec<&str> = ids
            .iter()
            .map(String::as_str)
            .filter(|id| found.iter().all(|saved| saved.id != *id))
            .collect();
        if !lost.is_empty() {
            return Err(missing(&format!("[{}]", lost.join(", "))).into());
        }
        for saved in &found {
            self.check(saved)?;
        }
        Ok(found)
    }

    /// The document of `given`, written now.
    fn document(&self, given: &Given, created: i64, now: i64) -> Value {
        let mut document = json!({
            "lastUpdatedTimeMs": now, "createdTimeMs": created, "tenant": self.reader.tenant,
            given.kind: given.content,
        });
        let names = self.reader.names();
        if !names.is_empty() {
            document["access"] = json!(names);
        }
        document
    }

    fn listed(&self, from: i64, (all, relation): (u64, &str), found: Vec<Saved>) -> Value {
        let shows = self.reader.sees_access();
        let found: Vec<Value> = found.into_iter().map(|saved| saved.shown(shows)).collect();
        json!({
            "startIndex": from, "totalHits": all, "totalHitRelation": relation,
            "observabilityObjectList": found,
        })
    }

    async fn delete(&self, ids: &[String]) -> Result<Value, Wrong> {
        self.named(ids).await?;
        let deleted = self.objects.delete(ids).await?;
        Ok(json!({"deleteResponseList": deleted}))
    }
}

fn missing(what: &str) -> OpenSearchError {
    let reason = format!("ObservabilityObject {what} not found");
    refused(StatusCode::NOT_FOUND, reason)
}

/// The answer to a request, counted.
fn answer(
    state: &AppState,
    query: &Params,
    result: Result<Value, Wrong>,
) -> Result<Response, Response> {
    let counts = &state.node.observability;
    match result {
        Ok(value) => {
            counts.answered(now());
            Ok(render::json(&value, render::is_pretty(query)?))
        }
        Err(Wrong(name, error)) => {
            counts.failed(name, now());
            Err(error.into())
        }
    }
}

/// Handles `POST /_plugins/_observability/object`: saves a notebook, a panel, a query, a chart, an application or a
/// timestamp.
///
/// # Errors
///
/// 400 for a body that cannot be read, 409 for an id that is taken.
#[utoipa::path(
    post,
    path = "/_plugins/_observability/object",
    responses(
        (status = 200, description = "`objectId`."),
        (status = 400, description = "A body that cannot be read."),
        (status = 409, description = "The id is taken.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    headers: HeaderMap,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let given = Given::parse(&body, None).map_err(OpenSearchError::from)?;
    let made = async {
        let ask = Ask::new(&state, caller.as_ref(), &headers, true)?;
        let made = now();
        let document = ask.document(&given, made, made);
        let id = ask.objects.create(given.id.as_deref(), &document).await?;
        Ok(json!({"objectId": id}))
    };
    answer(&state, &query, made.await)
}

/// Handles `PUT /_plugins/_observability/object/{id}`: changes the parts of an object that the body has.
///
/// # Errors
///
/// 404 when there is no such object, 409 when it has another type.
#[utoipa::path(
    put,
    path = "/_plugins/_observability/object/{id}",
    params(("id" = String, Path, description = "The object.")),
    responses(
        (status = 200, description = "`objectId`."),
        (status = 404, description = "There is no such object."),
        (status = 409, description = "The object has another type.")
    )
)]
pub async fn update(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let given = Given::parse(&body, Some(id)).map_err(OpenSearchError::from)?;
    let changed = async {
        let ask = Ask::new(&state, caller.as_ref(), &headers, true)?;
        let id = given.id.as_deref().unwrap_or_default();
        let saved = ask.one(id).await?;
        if shape::type_of(&saved.document) != Some(given.kind) {
            let reason = "Object type cannot be changed after creation";
            return Err(refused(StatusCode::CONFLICT, reason).into());
        }
        let document = ask.document(&given, saved.created(), now());
        ask.objects.change(id, &document).await?;
        Ok(json!({"objectId": id}))
    };
    answer(&state, &query, changed.await)
}

/// The ids that a request names in `list` and in its path.
fn ids(list: Option<&str>, path: Option<String>) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    let listed = list.into_iter().flat_map(|list| list.split(','));
    for id in listed.map(str::to_owned).chain(path) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// Answers a list, or the objects whose ids are given.
async fn found(
    state: &AppState,
    caller: Option<&Extension<Caller>>,
    id: Option<String>,
    headers: &HeaderMap,
    query: &Params,
) -> Result<Response, Response> {
    let most = state.node.settings.value(settings::LISTED);
    let asked = Asked::read(query, most.parse().unwrap_or(100))?;
    asked.validate().map_err(OpenSearchError::from)?;
    let ids = ids(params::last(query, "objectIdList"), id);
    let listed = async {
        let ask = Ask::new(state, caller, headers, false)?;
        if !ids.is_empty() {
            let found = ask.named(&ids).await?;
            let all = u64::try_from(found.len()).unwrap_or(u64::MAX);
            return Ok(ask.listed(0, (all, "eq"), found));
        }
        let search = asked.search(&ask.reader.tenant, &ask.reader.needs())?;
        let (total, relation, found) = ask.objects.search(&search).await?;
        Ok(ask.listed(asked.from, (total, &relation), found))
    };
    answer(state, query, listed.await)
}

/// Handles `GET /_plugins/_observability/object`: the objects, the one that changed longest ago first.
///
/// # Errors
///
/// 404 when one of `objectIdList` is not there, 406 for a field that cannot sort.
#[utoipa::path(
    get,
    path = "/_plugins/_observability/object",
    params(
        ("objectIdList" = Option<String>, Query, description = "Only these, by their ids."),
        ("objectType" = Option<String>, Query, description = "Only these types: `notebook`, `savedQuery`, `savedVisualization`, `operationalPanel`, `application`, `timestamp`."),
        ("name" = Option<String>, Query, description = "The name has all these words."),
        ("query" = Option<String>, Query, description = "A query string for the names."),
        ("createdTimeMs" = Option<String>, Query, description = "When it was made: a time, or two with `..` between them."),
        ("lastUpdatedTimeMs" = Option<String>, Query, description = "When it changed last."),
        ("sortField" = Option<String>, Query, description = "`lastUpdatedTimeMs` (the default), `createdTimeMs` or `name`."),
        ("sortOrder" = Option<String>, Query, description = "`asc` or `desc`."),
        ("fromIndex" = Option<i32>, Query, description = "How many to pass over."),
        ("maxItems" = Option<i32>, Query, description = "How many at most.")
    ),
    responses(
        (status = 200, description = "`observabilityObjectList` and `totalHits`."),
        (status = 404, description = "One of the ids is not there."),
        (status = 406, description = "A field that cannot sort.")
    )
)]
pub async fn list(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    headers: HeaderMap,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &asked::parameters())?;
    found(&state, caller.as_ref(), None, &headers, &query).await
}

/// Handles `GET /_plugins/_observability/object/{id}`.
///
/// # Errors
///
/// 404 when there is no such object.
#[utoipa::path(
    get,
    path = "/_plugins/_observability/object/{id}",
    params(("id" = String, Path, description = "The object.")),
    responses(
        (status = 200, description = "A list of the object."),
        (status = 404, description = "There is no such object.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &asked::parameters())?;
    found(&state, caller.as_ref(), Some(id), &headers, &query).await
}

/// Deletes the objects `ids`.
async fn gone(
    state: &AppState,
    caller: Option<&Extension<Caller>>,
    ids: Vec<String>,
    headers: &HeaderMap,
    query: &Params,
) -> Result<Response, Response> {
    let ids: Vec<String> = ids.into_iter().filter(|id| !id.trim().is_empty()).collect();
    if ids.is_empty() {
        let why = "either objectId or objectIdList is required";
        return Err((StatusCode::BAD_REQUEST, why).into_response());
    }
    let deleted = async {
        let ask = Ask::new(state, caller, headers, true)?;
        ask.delete(&ids).await
    };
    answer(state, query, deleted.await)
}

/// Handles `DELETE /_plugins/_observability/object`: deletes the objects of `objectIdList`, or none when one is missing.
///
/// # Errors
///
/// 400 without ids, 404 when one of them is not there.
#[utoipa::path(
    delete,
    path = "/_plugins/_observability/object",
    params(("objectIdList" = String, Query, description = "The ids, with commas between them.")),
    responses(
        (status = 200, description = "`deleteResponseList`: `OK` for each id."),
        (status = 400, description = "No ids."),
        (status = 404, description = "One of them is not there.")
    )
)]
pub async fn delete_many(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    headers: HeaderMap,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["objectIdList"])?;
    let ids = ids(params::last(&query, "objectIdList"), None);
    gone(&state, caller.as_ref(), ids, &headers, &query).await
}

/// Handles `DELETE /_plugins/_observability/object/{id}`. An `objectIdList` goes before the id of the path.
///
/// # Errors
///
/// 404 when there is no such object.
#[utoipa::path(
    delete,
    path = "/_plugins/_observability/object/{id}",
    params(("id" = String, Path, description = "The object.")),
    responses(
        (status = 200, description = "`deleteResponseList`: `OK` for the id."),
        (status = 404, description = "There is no such object.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["objectIdList"])?;
    let ids = match params::last(&query, "objectIdList") {
        Some(list) => ids(Some(list), None),
        None => vec![id],
    };
    gone(&state, caller.as_ref(), ids, &headers, &query).await
}

/// Handles `GET /_plugins/_observability/_local/stats`: what this node counted.
///
/// # Errors
///
/// 400 for a parameter it does not have.
#[utoipa::path(
    get,
    path = "/_plugins/_observability/_local/stats",
    responses((status = 200, description = "The answers since the node began, and what the last whole minute had."))
)]
pub async fn stats(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let shown = state.node.observability.shown(now());
    Ok(render::json(&shown, render::is_pretty(&query)?))
}

#[cfg(test)]
mod tests;
