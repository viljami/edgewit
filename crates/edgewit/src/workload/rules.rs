//! `_rules/workload_group`: rules that put searches in groups by their indices, users and roles (ADR 0411).
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/rule-based-autotagging/autotagging/>

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{error::IndexError, search::now};
use edgewit_workload::{
    rule::{Asked, Rule},
    rules::{Filter, check_feature},
};
use serde_json::json;

use super::{api, settings::MOST_RULES};
use crate::{
    error::OpenSearchError, explain::shape, indices::blocking, params, render, state::AppState,
};

type Params = Query<Vec<(String, String)>>;

/// The time of a change.
fn time() -> String {
    shape::time(u64::try_from(now()).unwrap_or_default())
}

/// Handles `GET /_rules/{feature_type}`: the rules, by their ids, 50 at a time.
///
/// # Errors
///
/// 404 for anything but `workload_group`, 400 for a parameter that cannot be.
#[utoipa::path(
    get,
    path = "/_rules/{feature_type}",
    params(
        ("feature_type" = String, Path, description = "`workload_group`."),
        ("index_pattern" = Option<String>, Query, description = "Only rules with one of these values."),
        ("principal.username" = Option<String>, Query, description = "Only rules with one of these users."),
        ("principal.role" = Option<String>, Query, description = "Only rules with one of these roles."),
        ("search_after" = Option<String>, Query, description = "Only rules after this id: `search_after` of the page before.")
    ),
    responses(
        (status = 200, description = "`rules`, and `search_after` when there may be more."),
        (status = 404, description = "There are no rules for this feature.")
    )
)]
pub async fn list(
    State(state): State<AppState>,
    Path(feature): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    shown(&state, &feature, None, (&uri, &query))
}

/// Handles `GET /_rules/{feature_type}/{id}`.
///
/// # Errors
///
/// 404 without the rule.
#[utoipa::path(
    get,
    path = "/_rules/{feature_type}/{id}",
    params(
        ("feature_type" = String, Path, description = "`workload_group`."),
        ("id" = String, Path, description = "The id of a rule.")
    ),
    responses(
        (status = 200, description = "`rules`: the rule."),
        (status = 404, description = "There is no such rule.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path((feature, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    shown(&state, &feature, Some(id), (&uri, &query))
}

fn shown(
    state: &AppState,
    feature: &str,
    id: Option<String>,
    (uri, query): (&Uri, &[(String, String)]),
) -> Result<Response, Response> {
    let filter = filter(feature, id, query).map_err(OpenSearchError::from)?;
    let (filter, names) = filter;
    params::check(uri, query, &names)?;
    let kept = state.node.workload.kept();
    let page = kept.rules.page(&filter).map_err(OpenSearchError::from)?;
    Ok(render::json(&page, render::is_pretty(query)?))
}

/// What the parameters `query` ask for, and the names of those that count.
fn filter<'a>(
    feature: &str,
    id: Option<String>,
    query: &'a [(String, String)],
) -> Result<(Filter, Vec<&'a str>), IndexError> {
    check_feature(feature)?;
    let mut filter = Filter::default();
    let mut names = vec!["id", "search_after"];
    for (name, text) in query {
        if filter.take(name, text)? {
            names.push(name);
        }
    }
    for name in ["id", "search_after"] {
        if params::last(query, name) == Some("") {
            return Err(IndexError::illegal_argument(format!(
                "{name} cannot be empty."
            )));
        }
    }
    let last = |name| params::last(query, name).map(str::to_owned);
    filter.id = id.or_else(|| last("id"));
    filter.after = last("search_after");
    Ok((filter, names))
}

/// Handles `PUT /_rules/{feature_type}`: makes a rule. The same rule again replaces itself.
///
/// # Errors
///
/// 400 for a rule that cannot be or that overlaps with another, 404 for anything but `workload_group`, 429 for one too many.
#[utoipa::path(
    put,
    path = "/_rules/{feature_type}",
    params(("feature_type" = String, Path, description = "`workload_group`.")),
    responses(
        (status = 200, description = "The rule, with its `id`."),
        (status = 400, description = "A rule that cannot be, or one for searches that another rule is for."),
        (status = 429, description = "There are as many rules as `wlm.autotagging.max_rules` allows.")
    )
)]
pub async fn put_new(
    State(state): State<AppState>,
    Path(feature): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: axum::body::Bytes,
) -> Result<Response, Response> {
    let asked = asked(&feature, &uri, &query, &body)?;
    let node = state.node;
    let made = blocking(move || {
        let most = node.settings.value(MOST_RULES).parse().unwrap_or(200);
        node.workload.change(|kept| {
            let made = kept.rules.create(asked, &kept.groups, (time(), most));
            made.map(Rule::shown)
        })
    });
    Ok(render::json(&made.await?, render::is_pretty(&query)?))
}

/// Handles `PUT /_rules/{feature_type}/{id}`: changes what the body names.
///
/// # Errors
///
/// 404 without the rule, and those of [`put_new`].
#[utoipa::path(
    put,
    path = "/_rules/{feature_type}/{id}",
    params(
        ("feature_type" = String, Path, description = "`workload_group`."),
        ("id" = String, Path, description = "The id of a rule.")
    ),
    responses(
        (status = 200, description = "The changed rule."),
        (status = 404, description = "There is no such rule.")
    )
)]
pub async fn put(
    State(state): State<AppState>,
    Path((feature, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
    body: axum::body::Bytes,
) -> Result<Response, Response> {
    let asked = asked(&feature, &uri, &query, &body)?;
    let node = state.node;
    let changed = blocking(move || {
        node.workload.change(|kept| {
            let changed = kept.rules.update(&id, asked, &kept.groups, time());
            changed.map(Rule::shown)
        })
    });
    Ok(render::json(&changed.await?, render::is_pretty(&query)?))
}

fn asked(
    feature: &str,
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
) -> Result<Asked, OpenSearchError> {
    check_feature(feature)?;
    let body = api::body(body)?;
    let asked = Asked::read(&body)?;
    params::check(uri, query, &[])?;
    Ok(asked)
}

/// Handles `DELETE /_rules/{feature_type}/{id}`.
///
/// # Errors
///
/// 404 for anything but `workload_group`.
#[utoipa::path(
    delete,
    path = "/_rules/{feature_type}/{id}",
    params(
        ("feature_type" = String, Path, description = "`workload_group`."),
        ("id" = String, Path, description = "The id of a rule.")
    ),
    responses((status = 200, description = "`acknowledged`: whether there was such a rule."))
)]
pub async fn delete(
    State(state): State<AppState>,
    Path((feature, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    check_feature(&feature).map_err(OpenSearchError::from)?;
    params::check(&uri, &query, &[])?;
    let node = state.node;
    let deleted = blocking(move || node.workload.change(|kept| Ok(kept.rules.delete(&id)))).await?;
    Ok(render::json(
        &json!({"acknowledged": deleted}),
        render::is_pretty(&query)?,
    ))
}
