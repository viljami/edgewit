//! Writing transforms: `PUT` and `DELETE /_plugins/_transform/{id}`, `_start` and `_stop`, and the `_preview` of one.

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{FromRef as _, Path, Query, State},
    http::{HeaderValue, Method, StatusCode, Uri, header},
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    search::{now, request},
};
use edgewit_security::user::User;
use edgewit_transform::{Refusal, definition::Definition, page, state, target};
use serde_json::{Value, json};

use super::{
    PATH,
    source::{self, NO_INDEX},
    store::{self, Entry, Stored},
};
use crate::{
    error::OpenSearchError,
    ism::teams::Keeper,
    node::Node,
    params, render,
    search::{Request, prepared::Prepared, scroll::Holders},
    security::{Caller, on_behalf, restrictions::Reader, user_name},
    sm_jobs::encode,
    state::AppState,
};

/// How many documents `_preview` shows at most, as in OpenSearch.
const PREVIEWED: u32 = 10;

/// The index that OpenSearch keeps transforms in, which its answers name.
const INDEX: &str = ".opendistro-ism-config";

/// What the user of a transform has to be allowed on its source, and on its target.
const SEARCH: &str = "indices:data/read/search";
const WRITE: &str = "indices:data/write/index";

type Params = Query<Vec<(String, String)>>;
type Who = Option<Extension<Caller>>;

/// Handles `PUT /_plugins/_transform`, which lacks the id.
///
/// # Errors
///
/// Always a 400.
#[utoipa::path(
    put,
    path = "/_plugins/_transform",
    responses((status = 400, description = "The id is missing."))
)]
pub async fn put_without_id() -> OpenSearchError {
    OpenSearchError::illegal_argument("Missing transform ID")
}

/// Handles `PUT /_plugins/_transform/{id}`: creates a transform, or with `if_seq_no` and `if_primary_term` changes its
/// schedule, description, page size or whether it is on. It reads and writes with the permissions of this user.
///
/// # Errors
///
/// 400 for a transform that cannot be used, 403 when the user may not search the source or write the target, 404 for a
/// source that is not there, 409 when the id exists or changed since `if_seq_no`.
#[utoipa::path(
    put,
    path = "/_plugins/_transform/{id}",
    params(("id" = String, Path, description = "The transform.")),
    responses(
        (status = 201, description = "The new transform."),
        (status = 200, description = "The changed transform."),
        (status = 409, description = "The id exists, or changed since `if_seq_no`.")
    )
)]
pub async fn put(
    State(state): State<AppState>,
    caller: Who,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let allowed = ["if_seq_no", "if_primary_term", "refresh"];
    params::check(&uri, &query, &allowed)?;
    let pretty = render::is_pretty(&query)?;
    let expected = match (
        params::long(&query, "if_seq_no")?,
        params::long(&query, "if_primary_term")?,
    ) {
        (None, None) => None,
        (seq_no, term) => Some((seq_no.unwrap_or(-2), term.unwrap_or(0))),
    };
    let new = parse(&body)?;
    keeper.check().map_err(OpenSearchError::from)?;
    let user = authorized(&state.node, caller.as_deref(), &new, &[WRITE])?;
    check_source(&state.engine, &new)?;
    let path = format!("{PATH}/{}", encode(&id));
    let written = store::edit(&state.node, move |stored| {
        if expected.is_some() {
            stored.used_by(&keeper, &id)?;
        }
        write(stored, &id, (new, user), expected).map(|entry| entry.show(&id))
    });
    let written = written.await?;
    let mut response = render::json(&written, pretty);
    if expected.is_none() {
        *response.status_mut() = StatusCode::CREATED;
        if let Ok(path) = HeaderValue::from_str(&path) {
            response.headers_mut().insert(header::LOCATION, path);
        }
    }
    Ok(response)
}

/// Stores the transform `id` that a user wrote: a new one, or with `expected`, a `_seq_no` and a term, a new version.
fn write<'a>(
    stored: &'a mut Stored,
    id: &str,
    (new, user): (Definition, Option<User>),
    expected: Option<(i64, i64)>,
) -> Result<&'a Entry, Refusal> {
    let conflict = |reason: String| Refusal {
        status: 409,
        kind: "version_conflict_engine_exception",
        reason: format!("[{id}]: version conflict, {reason}"),
    };
    let now = now();
    let old = stored.transforms.get(id);
    let (version, state, enabled_at) = match (expected, old) {
        (None, None) => (0, state::State::default(), None),
        (None, Some(old)) => {
            return Err(conflict(format!(
                "document already exists (current version [{}])",
                old.version
            )));
        }
        (Some(_), None) => return Err(stored.get(id).err().unwrap_or_else(|| Refusal::bad(id))),
        (Some((seq_no, term)), Some(old)) => {
            old.definition()?.check_update(&new)?;
            if u64::try_from(seq_no) != Ok(old.seq_no) || term != 1 {
                return Err(conflict(format!(
                    "required seqNo [{seq_no}], primary term [{term}]. current document has seqNo [{}] and primary \
                     term [1]",
                    old.seq_no
                )));
            }
            let enabled_at = old.transform["enabled_at"].as_i64();
            (old.version, old.state.clone(), enabled_at)
        }
    };
    let times = (now, enabled_at.or(Some(now)));
    let entry = Entry {
        version,
        seq_no: 0,
        transform: new.render(id, state.metadata_id.as_deref(), times),
        state,
        user,
    };
    Ok(stored.put(id, entry))
}

/// Handles `DELETE /_plugins/_transform/{ids}`: deletes transforms, not their targets.
///
/// # Errors
///
/// 409 for one that is on, without `force`.
#[utoipa::path(
    delete,
    path = "/_plugins/_transform/{id}",
    params(
        ("id" = String, Path, description = "The transforms, separated by commas."),
        ("force" = Option<bool>, Query, description = "Whether to delete transforms that are on.")
    ),
    responses(
        (status = 200, description = "What became of each, as in a `_bulk` answer."),
        (status = 409, description = "One is on.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(ids): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["force", "refresh"])?;
    let pretty = render::is_pretty(&query)?;
    let force = params::boolean(&query, "force")?.unwrap_or(false);
    let items = store::edit(&state.node, move |stored| {
        remove(stored, &keeper, &ids, force)
    });
    let items = items.await?;
    let answer = json!({"took": 0, "errors": false, "items": items});
    Ok(render::json(&answer, pretty))
}

/// Deletes the transforms `ids`, all or none, and says what became of each.
fn remove(
    stored: &mut Stored,
    keeper: &Keeper,
    ids: &str,
    force: bool,
) -> Result<Vec<Value>, Refusal> {
    let ids: Vec<&str> = ids.split(',').filter(|id| !id.is_empty()).collect();
    let of_others = |id: &&str| {
        let entry = stored.transforms.get(*id);
        entry.is_some_and(|entry| !keeper.may_use(entry.owners()))
    };
    if ids.iter().any(of_others) {
        let reason = format!(
            "Don't have permission to delete some/all transforms in [[{}]]",
            ids.join(", ")
        );
        return Err(Refusal::status(403, reason));
    }
    let is_on = |id: &&&str| stored.transforms.get(**id).is_some_and(Entry::is_enabled);
    let on: Vec<&str> = ids.iter().filter(is_on).copied().collect();
    if !on.is_empty() && !force {
        let reason = format!(
            "[{}] transform(s) are enabled, please disable them before deleting them or set force flag",
            on.join(", ")
        );
        return Err(Refusal::status(409, reason));
    }
    let gone = ids.into_iter().map(|id| {
        let removed = stored.transforms.remove(id);
        let (result, status) = match removed {
            Some(_) => ("deleted", 200),
            None => ("not_found", 404),
        };
        let seq_no = stored.next;
        stored.next += 1;
        json!({"delete": {
            "_index": INDEX,
            "_id": id,
            "_version": removed.map_or(1, |entry| entry.version + 1),
            "result": result,
            "forced_refresh": true,
            "_shards": {"total": 2, "successful": 1, "failed": 0},
            "_seq_no": seq_no,
            "_primary_term": 1,
            "status": status,
        }})
    });
    Ok(gone.collect())
}

/// Handles `POST /_plugins/_transform/{id}/_start`: turns the transform on. It runs when it is due next.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    post,
    path = "/_plugins/_transform/{id}/_start",
    params(("id" = String, Path, description = "The transform.")),
    responses(
        (status = 200, description = "The transform is on."),
        (status = 404, description = "No such transform.")
    )
)]
pub async fn start(
    State(state): State<AppState>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    turn((&state.node, keeper), id, (&uri, &query), true).await
}

/// Handles `POST /_plugins/_transform/{id}/_stop`: turns the transform off. A run ends soon, and goes on from there
/// after `_start`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    post,
    path = "/_plugins/_transform/{id}/_stop",
    params(("id" = String, Path, description = "The transform.")),
    responses(
        (status = 200, description = "The transform is off."),
        (status = 404, description = "No such transform.")
    )
)]
pub async fn stop(
    State(state): State<AppState>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    turn((&state.node, keeper), id, (&uri, &query), false).await
}

/// Turns the transform `id` on or off.
async fn turn(
    (node, keeper): (&Arc<Node>, Keeper),
    id: String,
    (uri, query): (&Uri, &[(String, String)]),
    on: bool,
) -> Result<Response, Response> {
    params::check(uri, query, &[])?;
    let pretty = render::is_pretty(query)?;
    let turned = store::edit(node, move |stored| {
        let mut entry = stored.used_by(&keeper, &id)?.clone();
        if entry.is_enabled() != on {
            let now = now();
            entry.enable(on, now);
            if on {
                entry.state.start(now);
            } else {
                entry.state.stop(now);
            }
            stored.put(&id, entry);
        }
        Ok(())
    });
    turned.await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `POST /_plugins/_transform/_preview`: the first documents that a transform would write. It stores nothing.
///
/// # Errors
///
/// Those of creating it, and those of its search.
#[utoipa::path(
    post,
    path = "/_plugins/_transform/_preview",
    responses(
        (status = 200, description = "The first `documents` of the target."),
        (status = 400, description = "A transform that cannot be used.")
    )
)]
pub async fn preview(
    state: State<AppState>,
    caller: Who,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    preview_at_root(state, caller, uri, query, body).await
}

/// Handles `POST /_plugins/_transform`, which does what `_preview` does.
///
/// # Errors
///
/// Those of `POST /_plugins/_transform/_preview`.
#[utoipa::path(
    post,
    path = "/_plugins/_transform",
    responses((status = 200, description = "The first `documents` of the target."))
)]
pub async fn preview_at_root(
    State(state): State<AppState>,
    caller: Who,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let transform = parse(&body)?;
    let caller = caller.as_deref();
    authorized(&state.node, caller, &transform, &[])?;
    let dates = check_source(&state.engine, &transform)?;
    let search = page::search(&transform, &transform.query, PREVIEWED, None, true);
    let request = Request {
        method: Method::POST,
        indexless: false,
        index: transform.source_index.clone(),
        uri,
        query,
        body: search.to_string().into(),
        user: user_name(caller),
        reader: Reader::new(caller),
    };
    let held = Holders::from_ref(&state);
    let (search, _) = Prepared::new(held, request, &[]).await?;
    let mut answer = Box::pin(search.run()).await?;
    let (buckets, _) = page::buckets(&mut answer);
    let documents: Vec<Value> = buckets
        .iter()
        .map(|bucket| page::document(&transform, bucket, &dates, None))
        .collect();
    Ok(render::json(&json!({"documents": documents}), pretty))
}

/// The transform in `body`, whose query and aggregations can be read.
fn parse(body: &[u8]) -> Result<Definition, OpenSearchError> {
    let unexpected = |expected: &str, found: &str| {
        IndexError::of(
            ErrorKind::ParsingException,
            format!(
                "Failed to parse object: expecting token of type [{expected}] but found [{found}]"
            ),
        )
    };
    let node = request::body(body)?;
    let node = node.ok_or_else(|| IndexError::parse("request body is required"))?;
    let first = node.fields().and_then(<[_]>::first);
    let first = first.ok_or_else(|| unexpected("FIELD_NAME", "END_OBJECT"))?;
    if first.value.fields().is_none() {
        return Err(unexpected("START_OBJECT", first.value.token()).into());
    }
    let body: Value = serde_json::from_slice(body)
        .map_err(|err| IndexError::parse(format!("Failed to parse content to map: {err}")))?;
    let transform = Definition::parse(&body, now())?;
    let search = page::search(&transform, &transform.query, 1, None, true);
    let search = request::body(search.to_string().as_bytes())?;
    request::search(search.as_ref(), None, None)?;
    Ok(transform)
}

/// The fields of the target that are times, when the source of `transform` is there and can be grouped.
fn check_source(
    engine: &Engine,
    transform: &Definition,
) -> Result<std::collections::BTreeSet<String>, OpenSearchError> {
    let indices = source::indices(engine, &transform.source_index);
    let Some(first) = indices.first() else {
        return Err(Refusal::status(404, NO_INDEX).into());
    };
    let issues = source::issues(transform, &indices);
    if !issues.is_empty() {
        return Err(Refusal::status(400, issues.join(" ")).into());
    }
    Ok(target::dates(transform, &first.mappings))
}

/// The caller, who has to be allowed to search the source of `transform`, and `on_target` its target. None when
/// security is off.
fn authorized(
    node: &Node,
    caller: Option<&Caller>,
    transform: &Definition,
    on_target: &[&'static str],
) -> Result<Option<User>, OpenSearchError> {
    let forwarder = &node.forwarder;
    if !forwarder.secured {
        return Ok(None);
    }
    let user = caller.map(|caller| caller.0.user.clone());
    let (Some(layer), Some(user)) = (forwarder.security.get(), user) else {
        return Err(OpenSearchError::security(
            "a transform needs the user who writes it, sign in",
        ));
    };
    on_behalf::allowed(layer, user.clone(), SEARCH, &transform.source_index)?;
    for action in on_target {
        on_behalf::allowed(layer, user.clone(), action, &transform.target_index)?;
    }
    Ok(Some(user))
}

#[cfg(test)]
mod tests;
