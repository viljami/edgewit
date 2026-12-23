//! Scroll (ADR 0034): `?scroll=` on `_search` opens a context over the searchers of the moment, `/_search/scroll`
//! fetches the next page from it, and `DELETE /_search/scroll` frees it. Each page is a `search_after` from the last
//! hit sent, on the client's sort with the shard and document as a tie-breaker, so a page costs one query.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/scroll/>

use std::{sync::Arc, time::Instant};

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    search::{self, pinned, request::Paging, request::SearchRequest, request::SortSpec},
};
use serde_json::{Value, json};

use crate::{
    cluster::Cluster,
    contexts::{self, Context, Contexts, Scroll},
    error::OpenSearchError,
    params,
    preference::{Only, Preference},
    render,
    security::{
        Caller,
        restrictions::{self, Reader},
        user_name,
    },
};

/// What continuing or freeing a scroll reads: this node's contexts, and in a cluster the nodes' (ADR 0094).
#[derive(Clone)]
pub struct Holders {
    pub contexts: Arc<Contexts>,
    pub engine: Arc<Engine>,
    pub cluster: Option<Arc<Cluster>>,
}

impl axum::extract::FromRef<crate::state::AppState> for Holders {
    fn from_ref(state: &crate::state::AppState) -> Self {
        Self {
            contexts: Arc::clone(&state.contexts),
            engine: Arc::clone(&state.engine),
            cluster: state.cluster.clone(),
        }
    }
}

/// The parameters of `/_search/scroll`.
const PARAMS: &[&str] = &["scroll", "scroll_id", "rest_total_hits_as_int"];

/// A keep-alive as a duration: a 400 for a value that is not a time value, and `wrap` around OpenSearch's error for
/// one over [`contexts::MAX_KEEP_ALIVE`].
pub(super) fn keep_alive(
    value: &str,
    name: &str,
    setting: &str,
    wrap: impl FnOnce(IndexError) -> IndexError,
) -> Result<std::time::Duration, OpenSearchError> {
    params::time_value(&[(name.to_owned(), value.to_owned())], name)?;
    let duration = params::duration(value).unwrap_or(contexts::MAX_KEEP_ALIVE);
    contexts::check_keep_alive(duration, value, setting).map_err(wrap)?;
    Ok(duration)
}

/// What of `parsed` OpenSearch does not allow in a scroll, in its order.
fn mistakes(parsed: &SearchRequest) -> Vec<String> {
    [
        (
            parsed.track_total_hits != Some(u64::MAX),
            "disabling [track_total_hits] is not allowed in a scroll context",
        ),
        (
            parsed.from > 0,
            "using [from] is not allowed in a scroll context",
        ),
        (parsed.size == 0, "[size] cannot be [0] in a scroll context"),
        (
            !parsed.rescore.is_empty(),
            "using [rescore] is not allowed in a scroll context",
        ),
    ]
    .into_iter()
    .filter(|(wrong, _)| *wrong)
    .map(|(_, mistake)| mistake.to_owned())
    .collect()
}

/// Opens a scroll for `parsed` over `index`, owned by `owner` when security is on and restricted as `reader` may
/// read, and answers its first page with `_scroll_id`. Later pages search the same restricted shards.
pub(super) async fn start(
    Holders {
        contexts,
        engine,
        cluster,
    }: Holders,
    (owner, reader): (Option<String>, Reader),
    (index, raw): (String, Bytes),
    mut parsed: SearchRequest,
    (keep, preference): (&str, Preference),
) -> Result<Value, Response> {
    let mistakes = mistakes(&parsed);
    let refused = if !mistakes.is_empty() {
        Some(IndexError::validations(&mistakes))
    } else if parsed.search_after.is_some() {
        Some(
            IndexError::of(
                ErrorKind::SearchException,
                "`search_after` cannot be used in a scroll context.",
            )
            .on_shard(&index),
        )
    } else {
        None
    };
    if let Some(refused) = refused {
        return Err(OpenSearchError::from(refused).into());
    }
    let keep_alive = keep_alive(keep, "scroll", "search.max_keep_alive", |error| {
        error.on_shard(&index)
    })?;
    // As in OpenSearch, a scroll has no `timeout`: a page cut short would lose the hits after it.
    parsed.timeout = None;
    parsed.paging = Paging::Scroll;
    if let Some(cluster) = cluster {
        let opened = (index.as_str(), raw.as_ref());
        return crate::cluster::scroll::open(
            (&cluster, &engine, &reader),
            owner,
            opened,
            parsed,
            keep_alive,
            &preference,
        )
        .await;
    }
    if reader.restricts() {
        let (targets, _) =
            restrictions::targets(&engine, &reader, &index).map_err(OpenSearchError::from)?;
        restrictions::refuse_masked(targets.iter().map(|(meta, _)| meta), &raw)
            .map_err(OpenSearchError::from)?;
    }
    super::searching(move || {
        open(
            &engine,
            &contexts,
            (owner, &reader),
            (&index, &preference.only()),
            parsed,
            keep_alive,
        )
    })
    .await
    .map_err(Response::from)
}

/// Opens a scroll for `parsed` over the shards of `index` that `only` keeps, as `reader` may read them, owned by
/// `owner`, and answers its first page with `_scroll_id`: what `?scroll=` and SQL's cursors (ADR 0049) share.
///
/// # Errors
///
/// The search's errors, and OpenSearch's 429 when too many scrolls are open.
pub(crate) fn open(
    engine: &Engine,
    contexts: &Contexts,
    (owner, reader): (Option<String>, &Reader),
    (index, only): (&str, &Only),
    mut parsed: SearchRequest,
    keep_alive: std::time::Duration,
) -> Result<Value, IndexError> {
    let (targets, filters) = restrictions::targets(engine, reader, index)?;
    let targets = only.keep(engine, index, targets);
    parsed.filters.clone_from(&filters);
    parsed.narrow.resolve(engine.catalog())?;
    let sorted = tie_break(&mut parsed);
    let mut context = Context::open(targets, filters, keep_alive, None);
    context.owner = owner;
    let result = pinned::with(&context.pins, || search::search(&context.targets, &parsed))?;
    let (mut body, after) = page(result, sorted);
    parsed.aggs = None;
    context.scroll = Some(Scroll {
        request: parsed,
        after,
        sorted,
    });
    body["_scroll_id"] = Value::String(contexts.insert(context)?);
    Ok(body)
}

/// The next page of the scroll `number`.
///
/// # Errors
///
/// `SearchContextMissingException` for a scroll that expired or was freed, and the search's errors.
pub(crate) fn fetch(
    contexts: &Contexts,
    number: u64,
    keep_alive: Option<std::time::Duration>,
) -> Result<Value, IndexError> {
    let Some(context) = contexts.touch(number, keep_alive) else {
        return Err(contexts::missing(number));
    };
    let Some(scroll) = &context.scroll else {
        return Err(contexts::missing(number));
    };
    let mut request = scroll.request.clone();
    request.search_after.clone_from(&scroll.after);
    let result = pinned::with(&context.pins, || search::search(&context.targets, &request))?;
    let (body, after) = page(result, scroll.sorted);
    if after.is_some() {
        contexts.advance(number, after);
    }
    Ok(body)
}

/// Appends the scroll's tie-breaker to the sort of `parsed`, `_score` first when the client gave no sort, and answers
/// whether the client gave one.
pub(crate) fn tie_break(parsed: &mut SearchRequest) -> bool {
    let sorted = !parsed.sort.is_empty();
    if !sorted {
        parsed.sort.push(sort_on("_score", true));
    }
    parsed.sort.push(sort_on("_shard_doc", false));
    sorted
}

fn sort_on(field: &str, descending: bool) -> SortSpec {
    SortSpec {
        field: field.to_owned(),
        descending,
        missing_first: false,
    }
}

/// A scroll page as `_search` answers it, and the sort values to continue after. The tie-breaker leaves the hits'
/// `sort`, and `sort` leaves them entirely when the client gave none.
fn page(result: search::SearchResult, sorted: bool) -> (Value, Option<Vec<Value>>) {
    let mut body = super::render_result(result);
    let after = trim(&mut body, sorted);
    (body, after)
}

/// Takes the tie-breaker out of the `sort` of the hits of `body`, a scroll page, and `sort` itself when the client
/// gave none, and answers the sort values to continue after.
pub(crate) fn trim(body: &mut Value, sorted: bool) -> Option<Vec<Value>> {
    let mut after = None;
    if let Some(hits) = body["hits"]["hits"].as_array_mut() {
        for hit in hits {
            let Some(hit) = hit.as_object_mut() else {
                continue;
            };
            let values = hit.remove("sort").and_then(|sort| match sort {
                Value::Array(values) => Some(values),
                _ => None,
            });
            if let Some(values) = values {
                if sorted {
                    let shown = values[..values.len().saturating_sub(1)].to_vec();
                    hit.insert("sort".into(), Value::Array(shown));
                }
                after = Some(values);
            }
        }
    }
    after
}

/// The scroll id and keep-alive of a `/_search/scroll` request, from the body, else from the URL.
fn scroll_request(
    path: Option<String>,
    query: &[(String, String)],
    body: &[u8],
) -> Result<(Option<String>, Option<String>), OpenSearchError> {
    let parsed: Value = if body.iter().all(u8::is_ascii_whitespace) {
        Value::Null
    } else {
        serde_json::from_slice(body).map_err(|error| {
            OpenSearchError::from(IndexError::parse(format!(
                "Failed to parse request body: {error}"
            )))
        })?
    };
    let text = |key: &str| parsed.get(key).and_then(Value::as_str).map(str::to_owned);
    let id = text("scroll_id")
        .or(path)
        .or_else(|| params::last(query, "scroll_id").map(str::to_owned));
    let keep = text("scroll").or_else(|| params::last(query, "scroll").map(str::to_owned));
    Ok((id, keep))
}

/// Handles `GET|POST /_search/scroll`: the next page of a scroll.
///
/// # Errors
///
/// 400 for a missing or malformed scroll id, 404 for a scroll that expired or was freed.
#[utoipa::path(
    method(get, post),
    path = "/_search/scroll",
    responses((status = 200, description = "The next page of hits, with `_scroll_id`."))
)]
pub async fn next(
    State(held): State<Holders>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let user = user_name(caller.as_deref());
    continue_scroll(held, user, None, uri, query, body).await
}

/// Handles `GET|POST /_search/scroll/{scroll_id}`, as `/_search/scroll`.
///
/// # Errors
///
/// As `/_search/scroll`.
#[utoipa::path(
    method(get, post),
    path = "/_search/scroll/{scroll_id}",
    params(("scroll_id" = String, Path, description = "The scroll id the last page answered.")),
    responses((status = 200, description = "The next page of hits, with `_scroll_id`."))
)]
pub async fn next_by_id(
    State(held): State<Holders>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let user = user_name(caller.as_deref());
    continue_scroll(held, user, Some(id), uri, query, body).await
}

async fn continue_scroll(
    Holders {
        contexts,
        engine,
        cluster,
    }: Holders,
    user: Option<String>,
    path: Option<String>,
    uri: Uri,
    query: Vec<(String, String)>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let as_int = super::options::total_as_int(&query)?;
    let started = Instant::now();
    let (id, keep) = scroll_request(path, &query, &body)?;
    let Some(id) = id else {
        return Err(OpenSearchError::from(IndexError::validation("scrollId is missing")).into());
    };
    let number = contexts::scroll_id(&id).map_err(OpenSearchError::from)?;
    if !contexts.belongs_to(number, user.as_deref()) {
        return Err(contexts::wrong_user().into());
    }
    // OpenSearch echoes the scroll id only when the request renews the keep-alive.
    let echo = keep.is_some().then(|| id.clone());
    let keep_alive = keep
        .map(|value| {
            keep_alive(
                &value,
                "scroll",
                "search.max_keep_alive",
                IndexError::on_no_shard,
            )
        })
        .transpose()?;
    let held = cluster
        .as_ref()
        .and_then(|_| contexts.touch(number, keep_alive))
        .filter(|context| context.held.is_some());
    let mut body = match (cluster, held) {
        (Some(cluster), Some(context)) => {
            crate::cluster::scroll::fetch((&cluster, &engine), number, context, keep_alive).await?
        }
        _ => super::searching(move || fetch(&contexts, number, keep_alive)).await?,
    };
    if let Some(id) = echo {
        body["_scroll_id"] = Value::String(id);
    }
    body["took"] = json!(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
    if as_int {
        super::options::plain_total(&mut body);
    }
    Ok(render::json(&body, pretty))
}

/// Handles `DELETE /_search/scroll`: frees the scrolls the body names.
///
/// # Errors
///
/// 400 when no scroll id is given or one does not parse.
#[utoipa::path(
    delete,
    path = "/_search/scroll",
    responses((status = 200, description = "`succeeded` and `num_freed`, the shard contexts freed."))
)]
pub async fn clear(
    State(held): State<Holders>,
    caller: Option<Extension<Caller>>,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let parsed: Value = if body.iter().all(u8::is_ascii_whitespace) {
        Value::Null
    } else {
        serde_json::from_slice(&body).map_err(|error| {
            OpenSearchError::from(IndexError::parse(format!(
                "Failed to parse request body: {error}"
            )))
        })?
    };
    let ids: Vec<String> = match parsed.get("scroll_id") {
        Some(Value::String(id)) => vec![id.clone()],
        Some(Value::Array(ids)) => ids
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    free(&held, user_name(caller.as_deref()).as_deref(), &query, &ids).await
}

/// Handles `DELETE /_search/scroll/{scroll_id}`: `_all`, or ids separated by commas.
///
/// # Errors
///
/// 400 when a scroll id does not parse.
#[utoipa::path(
    delete,
    path = "/_search/scroll/{scroll_id}",
    params(("scroll_id" = String, Path, description = "`_all`, or scroll ids separated by commas.")),
    responses((status = 200, description = "`succeeded` and `num_freed`, the shard contexts freed."))
)]
pub async fn clear_by_id(
    State(held): State<Holders>,
    caller: Option<Extension<Caller>>,
    Path(ids): Path<String>,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let ids: Vec<String> = ids.split(',').map(str::to_owned).collect();
    free(&held, user_name(caller.as_deref()).as_deref(), &query, &ids).await
}

/// Frees the scrolls `ids` names; one that another user opened is left open and not counted.
async fn free(
    Holders {
        contexts,
        engine,
        cluster,
    }: &Holders,
    user: Option<&str>,
    query: &[(String, String)],
    ids: &[String],
) -> Result<Response, Response> {
    let pretty = render::is_pretty(query)?;
    if ids.is_empty() {
        return Err(
            OpenSearchError::from(IndexError::validation("no scroll ids specified")).into(),
        );
    }
    let removed: Vec<Context> = if ids.iter().any(|id| id == "_all") {
        contexts
            .remove_all(true, user)
            .into_iter()
            .map(|(_, context)| context)
            .collect()
    } else {
        let numbers = ids
            .iter()
            .map(|id| contexts::scroll_id(id))
            .collect::<Result<Vec<u64>, IndexError>>()
            .map_err(OpenSearchError::from)?;
        numbers
            .into_iter()
            .filter(|number| contexts.belongs_to(*number, user))
            .filter_map(|number| contexts.remove(number))
            .collect()
    };
    let mut freed = 0;
    for context in removed {
        freed += context.targets.len();
        if let (Some(cluster), Some(held)) = (cluster, &context.held) {
            freed += crate::cluster::parts::free(cluster, engine, held).await;
        }
    }
    Ok(render::json(
        &json!({"succeeded": true, "num_freed": freed}),
        pretty,
    ))
}
