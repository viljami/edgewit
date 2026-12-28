//! The API of the findings: which documents matched queries of document-level monitors.

use axum::{
    Extension,
    extract::{Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_alerting::{Refusal, find};
use edgewit_security::user::User;
use serde_json::{Value, json};

use super::{
    Params,
    kept::{self, OF_MONITORS, Shelf},
    store,
    teams::Team,
};
use crate::{
    error::OpenSearchError,
    internal::{Failed, as_user, send_with},
    params, render,
    security::Caller,
    state::AppState,
};

const PARAMS: &[&str] = &[
    "findingId",
    "searchString",
    "size",
    "startIndex",
    "sortString",
    "sortOrder",
    "missing",
];

/// Handles `GET /_plugins/_alerting/findings/_search`: the findings, each with its document as this user may read it.
///
/// # Errors
///
/// 400 for a parameter that cannot be used.
#[utoipa::path(
    get,
    path = "/_plugins/_alerting/findings/_search",
    params(
        ("findingId" = Option<String>, Query, description = "Only this one."),
        ("searchString" = Option<String>, Query, description = "Words in the names of the monitor and the index, and in the queries."),
        ("sortString" = Option<String>, Query, description = "The field to sort by, `id` by default."),
        ("sortOrder" = Option<String>, Query, description = "`asc` or `desc`."),
        ("size" = Option<usize>, Query, description = "How many, 20 by default."),
        ("startIndex" = Option<usize>, Query, description = "The first.")
    ),
    responses((status = 200, description = "`findings` and `total_findings`."))
)]
pub async fn search(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let mut body = find::findings(&query).map_err(OpenSearchError::from)?;
    let team = Team::of(&state, caller.as_ref());
    team.narrow(&store::read(&state).await?, &mut body);
    let user = caller.map(|caller| caller.0.0.user.clone());
    let found = found(&state, &OF_MONITORS, user.as_ref(), &body).await;
    let (findings, total) = found.map_err(refused)?;
    let findings: Vec<Value> = findings
        .into_iter()
        .map(|(finding, documents)| json!({"finding": finding, "document_list": documents}))
        .collect();
    let answer = json!({"total_findings": total, "findings": findings});
    Ok(render::json(&answer, pretty))
}

/// The findings in `shelf` that the search `body` finds, each with its documents as `user` may read them, and how many
/// there are.
pub(crate) async fn found(
    state: &AppState,
    shelf: &Shelf,
    user: Option<&User>,
    body: &Value,
) -> Result<(Vec<(Value, Vec<Value>)>, Value), Failed> {
    let api = state.node.alerting.api().map_err(|error| Failed {
        status: error.status().as_u16(),
        reason: error.reason().to_owned(),
    })?;
    let mut found = kept::find_findings(&api, shelf, body).await?;
    let Value::Array(mut hits) = found["hits"]["hits"].take() else {
        return Err(Failed::without_answer("the search has no hits"));
    };
    let findings: Vec<Value> = hits.iter_mut().map(|hit| hit["_source"].take()).collect();
    let wanted: Vec<Value> = findings.iter().flat_map(documents).collect();
    let mut shown = documents_of(state, &api, user, &wanted).await?.into_iter();
    let findings = findings.into_iter().map(|finding| {
        let count = documents(&finding).count();
        (finding, shown.by_ref().take(count).collect())
    });
    Ok((findings.collect(), found["hits"]["total"]["value"].take()))
}

/// The documents of a finding, as an `_mget` names them.
fn documents(finding: &Value) -> impl Iterator<Item = Value> + '_ {
    let ids = finding["related_doc_ids"].as_array().into_iter().flatten();
    ids.map(|id| json!({"_index": finding["index"], "_id": id}))
}

/// What `user` may read of the documents `wanted`. One that is gone or hidden is shown as not found.
async fn documents_of(
    state: &AppState,
    api: &axum::Router,
    user: Option<&User>,
    wanted: &[Value],
) -> Result<Vec<Value>, Failed> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let (api, extensions) = as_user(&state.node, api, user, "request")?;
    let body = json!({"docs": wanted});
    let answer = send_with(api, Method::POST, "/_mget", Some(&body), extensions).await;
    // Who may read none of the indices gets a refusal of the whole request.
    let answer = answer.unwrap_or_default();
    let shown = wanted.iter().enumerate().map(|(at, wanted)| {
        let document = &answer["docs"][at];
        let source = Some(&document["_source"]).filter(|source| source.is_object());
        json!({
            "index": wanted["_index"],
            "id": wanted["_id"],
            "found": source.is_some(),
            "document": source.map_or_else(String::new, Value::to_string),
        })
    });
    Ok(shown.collect())
}

fn refused(failed: Failed) -> OpenSearchError {
    Refusal::status(failed.status, failed.reason).into()
}
