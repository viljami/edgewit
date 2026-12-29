//! Comments on alerts (ADR 0355): `_plugins/_alerting/comments`.

use axum::{
    Extension, Router,
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri},
    response::Response,
};
use edgewit_alerting::{
    Refusal,
    alert::Alert,
    comment::{self, Author, Comment, HISTORY},
};
use edgewit_core::{error::IndexError, id};
use serde_json::{Value, json};

use super::{
    Params, kept,
    monitors::MONITOR,
    parse, store,
    teams::{self, Team},
    workflows::WORKFLOW,
};
use crate::{
    cluster_settings::Store,
    error::OpenSearchError,
    internal::{Failed, answer, send},
    params, render,
    security::{Caller, audit::now_millis},
    state::AppState,
};

/// Whether there are comments.
pub const ENABLED: &str = "plugins.alerting.comments_enabled";
/// The longest comment, in characters.
pub const LONGEST: &str = "plugins.alerting.max_comment_character_length";
/// The most comments on one alert.
pub const MOST: &str = "plugins.alerting.max_comments_per_alert";
/// How many of an alert's comments messages can show, the newest first.
pub const SHOWN: &str = "plugins.alerting.max_comments_per_notification";

/// The most alerts whose comments a search looks through while teams are apart: what one search finds.
const MAX_ALERTS: usize = 10_000;

/// Handles `POST /_plugins/_alerting/comments/{id}`: writes a comment on an alert, of a monitor or a workflow.
///
/// # Errors
///
/// 400 for a comment that says nothing or too much, or one too many, 404 without the alert, 403 when comments are off.
#[utoipa::path(
    post,
    path = "/_plugins/_alerting/comments/{id}",
    params(("id" = String, Path, description = "The alert, or the comment to change or delete.")),
    responses(
        (status = 201, description = "The comment, with its `_id`."),
        (status = 400, description = "It says nothing or too much, or there are too many."),
        (status = 404, description = "No such alert.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(alert): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = asked(&state, &uri, &query)?;
    let settings = &state.node.settings;
    let content = said(settings, &body)?;
    let api = state.node.alerting.api()?;
    // So that two at once are not one too many.
    let busy = state.node.alerting.busy(&alert);
    let _busy = busy.lock().await;
    let named = json!({"query": {"term": {"id": alert}}, "size": 1});
    let found = kept::find(&api, &kept::OF_MONITORS, &named)
        .await
        .map_err(refused)?;
    let on = &found["hits"]["hits"][0]["_source"];
    if on.is_null() {
        return Err(not_found("Alert").into());
    }
    let team = Team::of(&state, caller.as_ref());
    check_alert(&team, &store::read(&state).await?, on).map_err(OpenSearchError::from)?;
    let on_it =
        json!({"query": {"term": {"entity_id": alert}}, "size": 0, "track_total_hits": true});
    let already = find(&api, &on_it).await?["hits"]["total"]["value"].as_u64();
    let most = number(settings, MOST);
    if already.unwrap_or(0) >= most {
        // The missing space is OpenSearch's.
        let reason = format!(
            "This request would create more than the allowed number of Commentsfor this Alert: {most}"
        );
        return Err(OpenSearchError::from(Refusal::bad(reason)).into());
    }
    let id = id::generate().map_err(|err| refused(Failed::without_answer(err.to_string())))?;
    let now = now_millis();
    let author = caller.map(|caller| Author {
        name: caller.0.0.user.name.clone(),
    });
    let comment = Comment::new(alert, content, author, now);
    let index = kept::histories::COMMENTS.to_owned();
    let made = kept::create(&api, &state.engine, &index, &comment::index()).await;
    made.map_err(refused)?;
    let at = Place { index, id };
    let mut response = render::json(&at.write(&api, &comment, "").await?, pretty);
    *response.status_mut() = StatusCode::CREATED;
    Ok(response)
}

/// Handles `PUT /_plugins/_alerting/comments/{id}`: changes what a comment says.
///
/// # Errors
///
/// Those of `POST`; 404 without the comment, 403 for the comment of another user, unless the role is `all_access`.
#[utoipa::path(
    put,
    path = "/_plugins/_alerting/comments/{id}",
    params(("id" = String, Path, description = "The comment.")),
    responses(
        (status = 200, description = "The comment."),
        (status = 403, description = "Somebody else wrote it."),
        (status = 404, description = "No such comment.")
    )
)]
pub async fn update(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = asked(&state, &uri, &query)?;
    let content = said(&state.node.settings, &body)?;
    let api = state.node.alerting.api()?;
    let (at, mut comment, version) = kept_as(&api, id).await?;
    let reason = "Comment can only be edited by Admin or author of comment";
    check_author(caller.as_deref(), &comment, reason)?;
    comment.change(content, now_millis());
    Ok(render::json(
        &at.write(&api, &comment, &version).await?,
        pretty,
    ))
}

/// Handles `DELETE /_plugins/_alerting/comments/{id}`.
///
/// # Errors
///
/// 404 without the comment, 403 for the comment of another user, unless the role is `all_access`.
#[utoipa::path(
    delete,
    path = "/_plugins/_alerting/comments/{id}",
    params(("id" = String, Path, description = "The comment.")),
    responses(
        (status = 200, description = "Its `_id`."),
        (status = 403, description = "Somebody else wrote it."),
        (status = 404, description = "No such comment.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = asked(&state, &uri, &query)?;
    let team = Team::of(&state, caller.as_ref());
    team.check().map_err(OpenSearchError::from)?;
    let api = state.node.alerting.api()?;
    let (at, comment, _) = kept_as(&api, id).await?;
    let reason = "Not allowed to delete this comment!";
    check_author(caller.as_deref(), &comment, reason)?;
    let path = format!("/{}/_doc/{}?refresh=true", at.index, at.id);
    let deleted = send(api.as_ref().clone(), Method::DELETE, &path, None).await;
    deleted.map_err(refused)?;
    Ok(render::json(&json!({"_id": at.id}), pretty))
}

/// Handles `POST /_plugins/_alerting/comments/_search`: a search of the comments, with a query as any other.
///
/// # Errors
///
/// 400 without a body or for one that cannot be read, 403 when comments are off.
#[utoipa::path(
    post,
    path = "/_plugins/_alerting/comments/_search",
    responses((status = 200, description = "The comments as search hits."))
)]
pub async fn search_post(
    state: State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    query: Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    search(state, caller, uri, query, body).await
}

/// Handles `GET /_plugins/_alerting/comments/_search`, which does what `POST` does.
///
/// # Errors
///
/// Those of `POST`.
#[utoipa::path(
    get,
    path = "/_plugins/_alerting/comments/_search",
    responses((status = 200, description = "The comments as search hits."))
)]
pub async fn search(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = asked(&state, &uri, &query)?;
    if body.is_empty() {
        let reason = "request body or source parameter is required";
        return Err(OpenSearchError::from(IndexError::parse(reason)).into());
    }
    let mut body = parse(&body)?;
    if let Some(fields) = body.as_object_mut() {
        for shown in ["version", "seq_no_primary_term"] {
            fields.insert(shown.to_owned(), json!(true));
        }
    }
    let api = state.node.alerting.api()?;
    let team = Team::of(&state, caller.as_ref());
    if let Some(seen) = team.filter(&store::read(&state).await?) {
        narrow(&api, seen, &mut body).await?;
    }
    let found = answer(api.as_ref().clone(), Method::POST, &all(), Some(&body)).await;
    let (status, mut found) = found.map_err(refused)?;
    let hits = found["hits"].get_mut("hits").and_then(Value::as_array_mut);
    for hit in hits.into_iter().flatten() {
        // Who may see comments need not know more of their authors than the name.
        if let Some(user) = hit["_source"].get_mut("user") {
            *user = user["name"].take();
        }
    }
    let mut response = render::json(&found, pretty);
    *response.status_mut() = status;
    Ok(response)
}

/// Refuses a comment on `alert` from another team than the one of its monitor or workflow.
fn check_alert(team: &Team, stored: &store::Monitors, alert: &Value) -> Result<(), Refusal> {
    let id = |field: &str| alert[field].as_str().unwrap_or_default().to_owned();
    let monitor = id("monitor_id");
    if monitor.is_empty() {
        let workflow = id("workflow_id");
        return team.check_use(WORKFLOW, &workflow, stored.workflows.get(&workflow));
    }
    team.check_use(MONITOR, &monitor, stored.monitors.get(&monitor))
}

/// Lets the search `body` find only comments on alerts that `seen` finds.
async fn narrow(api: &Router, seen: Value, body: &mut Value) -> Result<(), OpenSearchError> {
    let Some(fields) = body.as_object_mut() else {
        return Ok(());
    };
    // What these find does not have to match the query.
    let outside = ["aggs", "aggregations", "suggest"];
    if let Some(name) = outside.iter().find(|name| fields.contains_key(**name)) {
        let reason = format!(
            "[{name}] cannot be used on comments while [{}] is on",
            teams::FILTER
        );
        return Err(Refusal::bad(reason).into());
    }
    let alerts = json!({"query": seen, "size": MAX_ALERTS, "_source": ["id"]});
    let found = kept::find(api, &kept::OF_MONITORS, &alerts).await;
    let mut found = found.map_err(refused)?;
    let hits = found["hits"]["hits"].as_array_mut();
    let ids = hits
        .into_iter()
        .flatten()
        .map(|hit| hit["_source"]["id"].take());
    let ids: Vec<Value> = ids.collect();
    let mut query = vec![json!({"terms": {"entity_id": ids}})];
    query.extend(fields.remove("query"));
    fields.insert("query".to_owned(), json!({"bool": {"must": query}}));
    Ok(())
}

/// Gives each of `alerts` its newest comments, for messages.
pub(super) async fn add(
    api: &Router,
    settings: &Store,
    alerts: &mut [Alert],
) -> Result<(), Failed> {
    if alerts.is_empty() || !settings.is_on(ENABLED) {
        return Ok(());
    }
    let ids: Vec<&String> = alerts.iter().map(|alert| &alert.id).collect();
    let body = json!({
        "size": 0,
        "query": {"terms": {"entity_id": ids}},
        "aggs": {"alerts": {
            "terms": {"field": "entity_id", "size": ids.len()},
            "aggs": {"newest": {"top_hits": {
                "size": number(settings, SHOWN).min(100),
                "sort": [{"created_time": "desc"}],
            }}},
        }},
    });
    let found = send(api.clone(), Method::POST, &all(), Some(&body)).await?;
    let buckets = found["aggregations"]["alerts"]["buckets"].as_array();
    for bucket in buckets.into_iter().flatten() {
        let Some(alert) = alerts.iter_mut().find(|alert| bucket["key"] == alert.id) else {
            continue;
        };
        let hits = bucket["newest"]["hits"]["hits"].as_array();
        let comments = hits.into_iter().flatten().map(|hit| {
            serde_json::from_value(hit["_source"].clone()).map_err(Failed::without_answer)
        });
        alert.comments = comments.collect::<Result<_, _>>()?;
    }
    Ok(())
}

/// Checks the parameters and that comments are on, and answers whether the answer is to be pretty.
fn asked(state: &AppState, uri: &Uri, query: &Params) -> Result<bool, OpenSearchError> {
    params::check(uri, query, &[])?;
    if !state.node.settings.is_on(ENABLED) {
        let reason = "Comments for Alerting is currently disabled";
        return Err(Refusal::status(403, reason).into());
    }
    Ok(params::boolean(query, "pretty")?.unwrap_or(false))
}

fn number(settings: &Store, name: &str) -> u64 {
    settings.value(name).parse().unwrap_or(u64::MAX)
}

/// What the comment in `body` says.
fn said(settings: &Store, body: &[u8]) -> Result<String, OpenSearchError> {
    if body.is_empty() {
        return Err(IndexError::parse("request body is required").into());
    }
    let most = usize::try_from(number(settings, LONGEST)).unwrap_or(usize::MAX);
    Ok(comment::content(&parse(body)?, most)?)
}

/// Where all comments are searched.
fn all() -> String {
    format!("/{HISTORY}*/_search?ignore_unavailable=true&expand_wildcards=all")
}

async fn find(api: &Router, body: &Value) -> Result<Value, OpenSearchError> {
    let found = send(api.clone(), Method::POST, &all(), Some(body)).await;
    found.map_err(refused)
}

/// Where a comment is kept.
struct Place {
    index: String,
    id: String,
}

impl Place {
    /// Writes `comment` there, if it still is as `version` says, and answers what the API shows.
    async fn write(
        &self,
        api: &Router,
        comment: &Comment,
        version: &str,
    ) -> Result<Value, OpenSearchError> {
        let document =
            serde_json::to_value(comment).map_err(|err| refused(Failed::without_answer(err)))?;
        let path = format!("/{}/_doc/{}?refresh=true{version}", self.index, self.id);
        let written = send(api.clone(), Method::PUT, &path, Some(&document)).await;
        let written = written.map_err(refused)?;
        Ok(json!({
            "_id": self.id,
            "_seq_no": written["_seq_no"],
            "_primary_term": written["_primary_term"],
            "comment": comment.render(),
        }))
    }
}

/// The comment `id`, where it is, and the parameters that ask for this version of it.
async fn kept_as(api: &Router, id: String) -> Result<(Place, Comment, String), OpenSearchError> {
    let named = json!({"query": {"ids": {"values": [id]}}, "size": 1, "seq_no_primary_term": true});
    let mut found = find(api, &named).await?;
    let hit = found.pointer_mut("/hits/hits/0").map(Value::take);
    let hit = hit.unwrap_or_default();
    let Some(index) = hit["_index"].as_str().map(str::to_owned) else {
        return Err(not_found("Comment"));
    };
    let comment = serde_json::from_value(hit["_source"].clone());
    let comment = comment.map_err(|err| refused(Failed::without_answer(err)))?;
    let version = format!(
        "&if_seq_no={}&if_primary_term={}",
        hit["_seq_no"], hit["_primary_term"]
    );
    Ok((Place { index, id }, comment, version))
}

/// Refuses with `reason` when `comment` is of another user than the caller, who has not all rights.
fn check_author(
    caller: Option<&Caller>,
    comment: &Comment,
    reason: &str,
) -> Result<(), OpenSearchError> {
    let Some(Caller(subject)) = caller else {
        return Ok(());
    };
    if comment.is_open_to(&subject.user.name, subject.roles().iter()) {
        return Ok(());
    }
    Err(Refusal::status(403, reason).into())
}

fn not_found(what: &str) -> OpenSearchError {
    Refusal::status(404, format!("{what} not found")).into()
}

fn refused(failed: Failed) -> OpenSearchError {
    Refusal::status(failed.status, failed.reason).into()
}
