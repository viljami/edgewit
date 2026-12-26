//! What people wrote, as they find, read and delete it.

use axum::{
    http::StatusCode,
    response::{IntoResponse as _, Response},
};
use edgewit_core::search::request;
use serde_json::{Value, json};

use super::{Answer, Ask, missing, refused, store::Kind};
use crate::{error::OpenSearchError, internal, render};

/// How many are listed when the body does not say it.
const LISTED: u32 = 1000;

pub(super) fn answered((status, value): (StatusCode, Value), pretty: bool) -> Response {
    (status, render::json(&value, pretty)).into_response()
}

/// Handles `GET /_plugins/_search_relevance/{things}`: all of them, the newest first. The body can have a `size` and a
/// `sort`.
///
/// # Errors
///
/// 400 for a sort that cannot be used.
#[utoipa::path(
    get,
    path = "/_plugins/_search_relevance/{things}",
    params(("things" = String, Path, description = "`query_sets`, `search_configurations`, `judgments` or `experiments`.")),
    responses((status = 200, description = "They are the hits of a search."))
)]
pub async fn list(ask: &Ask, kind: Kind) -> Answer {
    let pretty = ask.checked()?;
    let given = if has_body(ask)? {
        Some(ask.read()?)
    } else {
        None
    };
    let given = |name| {
        given
            .as_ref()
            .map_or(&Value::Null, |given| given.value(name))
    };
    let sort =
        Some(given("sort")).filter(|sort| sort.as_object().is_some_and(|sort| !sort.is_empty()));
    let newest = json!({"timestamp": {"order": "desc"}});
    let body = json!({
        "size": given("size").as_u64().unwrap_or(LISTED.into()), "sort": [sort.unwrap_or(&newest)],
    });
    found(ask, kind, &body, pretty).await
}

/// Handles `GET /_plugins/_search_relevance/{things}/{id}`.
///
/// # Errors
///
/// 404 when it is not there.
#[utoipa::path(
    get,
    path = "/_plugins/_search_relevance/{things}/{id}",
    params(
        ("things" = String, Path, description = "`query_sets`, `search_configurations`, `judgments` or `experiments`."),
        ("id" = String, Path, description = "Its id.")
    ),
    responses(
        (status = 200, description = "It is the only hit of a search."),
        (status = 404, description = "It is not there.")
    )
)]
pub async fn get(ask: &Ask, kind: Kind, id: &str) -> Answer {
    let pretty = ask.checked()?;
    let body = json!({"query": {"term": {"_id": id}}, "size": 1});
    let found = ask.access()?.search(kind, &body).await;
    let found = found.map_err(OpenSearchError::from)?;
    if found.1["hits"]["hits"][0].is_null() {
        return Err(missing(id));
    }
    Ok(answered(found, pretty))
}

fn has_body(ask: &Ask) -> Result<bool, OpenSearchError> {
    Ok(request::body(&ask.body)?.is_some())
}

async fn found(ask: &Ask, kind: Kind, body: &Value, pretty: bool) -> Answer {
    let found = ask.access()?.search(kind, body).await;
    Ok(answered(found.map_err(OpenSearchError::from)?, pretty))
}

/// Handles `GET /_plugins/_search_relevance/{things}/_search`: a search of them. The results of experiments, which can be
/// long, are only there when the `_source` says so.
///
/// # Errors
///
/// Those of a search.
#[utoipa::path(
    get,
    path = "/_plugins/_search_relevance/{things}/_search",
    params(("things" = String, Path, description = "`query_sets`, `search_configurations`, `judgments` or `experiments`.")),
    responses((status = 200, description = "What the search found."))
)]
pub async fn search(ask: &Ask, kind: Kind) -> Answer {
    let pretty = ask.checked()?;
    let mut body = if has_body(ask)? {
        Value::Object(ask.read()?.0)
    } else {
        json!({})
    };
    internal::check_reach(&ask.state.node, &body)?;
    if kind == Kind::Experiments && body["_source"].is_null() {
        body["_source"] = json!({"excludes": ["results"]});
    }
    found(ask, kind, &body, pretty).await
}

/// Handles `POST /_plugins/_search_relevance/{things}/_search`: the search of `GET`.
///
/// # Errors
///
/// Those of a search.
#[utoipa::path(
    post,
    path = "/_plugins/_search_relevance/{things}/_search",
    params(("things" = String, Path, description = "`query_sets`, `search_configurations`, `judgments` or `experiments`.")),
    responses((status = 200, description = "What the search found."))
)]
pub async fn search_post(ask: &Ask, kind: Kind) -> Answer {
    search(ask, kind).await
}

/// Handles `DELETE /_plugins/_search_relevance/{things}/{id}`. With an experiment go its results.
///
/// # Errors
///
/// 404 when it is not there, 409 while an experiment uses it.
#[utoipa::path(
    delete,
    path = "/_plugins/_search_relevance/{things}/{id}",
    params(
        ("things" = String, Path, description = "`query_sets`, `search_configurations`, `judgments` or `experiments`."),
        ("id" = String, Path, description = "Its id.")
    ),
    responses(
        (status = 200, description = "It is gone."),
        (status = 404, description = "It was not there."),
        (status = 409, description = "An experiment uses it.")
    )
)]
pub async fn delete(ask: &Ask, kind: Kind, id: &str) -> Answer {
    let pretty = ask.checked()?;
    let access = ask.access()?;
    let used = match kind {
        Kind::Queries => Some(("query set", "querySetId")),
        Kind::Configurations => Some(("search configuration", "searchConfigurationList")),
        Kind::Judgments => Some(("judgement", "judgmentList")),
        _ => None,
    };
    if let Some((what, field)) = used {
        let by = access.used_by(field, id).await;
        let by = by.map_err(OpenSearchError::from)?;
        if !by.is_empty() {
            let by = by.join(", ");
            return Err(refused(
                409,
                format!(
                    "{what} cannot be deleted as it is currently used by experiments with ids {by}"
                ),
            ));
        }
    }
    let deleted = access.delete(kind, id).await;
    let deleted = deleted.map_err(OpenSearchError::from)?;
    if kind == Kind::Experiments {
        access.clear(id).await.map_err(OpenSearchError::from)?;
        let scheduled = access.get(Kind::Jobs, id).await;
        if scheduled.map_err(OpenSearchError::from)?.is_some() {
            access.unschedule(id).await.map_err(OpenSearchError::from)?;
        }
    }
    Ok(answered(deleted, pretty))
}
