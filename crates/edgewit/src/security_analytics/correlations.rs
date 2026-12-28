//! The API of the correlation rules, which say which findings belong together, and of the findings that do:
//! `_plugins/_security_analytics/correlation/rules`, `correlations` and `findings/correlate`.

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_find::{Entry, Finder};
use edgewit_security::user::User;
use edgewit_siem::{
    Kind, Refusal,
    correlation::{self, Near, Rule, SINCE},
};
use serde_json::{Value, json};

use super::{Hit, Params, change, checked, needs_search, new_id};
use crate::{
    alerting::{
        kept::{self, OF_DETECTORS},
        monitors::checks::may_search,
        parse,
        store::{self, Monitors, Stored},
    },
    error::OpenSearchError,
    params, render,
    security::{Caller, audit::now_millis},
    state::AppState,
};

/// The most correlation rules there can be: each new finding is held against all.
const MAX_RULES: usize = 100;

/// The index that OpenSearch keeps them in, which its answers name.
const INDEX: &str = ".opensearch-sap-correlation-rules-config";

/// How a search looks through them.
const RULES: Finder = Finder {
    what: "correlation rules",
    prefix: "rule.",
    words: &["name"],
};

/// How far around a finding, or before now, pairs are looked for by default, in milliseconds.
const WINDOW: i64 = 5 * 60 * 1000;

/// Handles `POST /_plugins/_security_analytics/correlation/rules`: adds a rule, which looks at what is found from now on.
///
/// # Errors
///
/// 400 for a rule that cannot be used, 403 when the user may not search its indices.
#[utoipa::path(
    post,
    path = "/_plugins/_security_analytics/correlation/rules",
    responses(
        (status = 201, description = "The rule, with its `_id`."),
        (status = 400, description = "A rule that cannot be used.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let (rule, user) = requested(&state, caller, &body)?;
    let answer = keep(&state, new_id()?, rule, user).await?;
    let mut response = render::json(&answer, pretty);
    *response.status_mut() = StatusCode::CREATED;
    Ok(response)
}

/// Handles `PUT /_plugins/_security_analytics/correlation/rules/{id}`: replaces a rule, or makes one with this id.
///
/// # Errors
///
/// Those of `POST`.
#[utoipa::path(
    put,
    path = "/_plugins/_security_analytics/correlation/rules/{id}",
    params(("id" = String, Path, description = "The rule.")),
    responses(
        (status = 200, description = "The rule."),
        (status = 400, description = "A rule that cannot be used.")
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
    let pretty = checked(&uri, &query, &[])?;
    let (rule, user) = requested(&state, caller, &body)?;
    let answer = keep(&state, id, rule, user).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `DELETE /_plugins/_security_analytics/correlation/rules/{id}`, whether there is such a rule or not. What it
/// put together stays.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    delete,
    path = "/_plugins/_security_analytics/correlation/rules/{id}",
    params(("id" = String, Path, description = "The rule.")),
    responses((status = 200, description = "`acknowledged`."))
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["refresh"])?;
    change(&state, move |kept| {
        if kept.correlations.remove(&id).is_some() {
            kept.next += 1;
        }
        Ok(())
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `POST /_plugins/_security_analytics/correlation/rules/_search`: finds rules with a query over their fields.
///
/// # Errors
///
/// 400 for a query that is not supported here.
#[utoipa::path(
    post,
    path = "/_plugins/_security_analytics/correlation/rules/_search",
    responses(
        (status = 200, description = "The rules as search hits."),
        (status = 400, description = "A query that is not supported here.")
    )
)]
pub async fn search(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    needs_search(&body)?;
    let kept = store::read(&state).await?.correlations.into_iter();
    let kept = kept.map(|(id, stored)| {
        let source = stored.monitor;
        let hit = Hit {
            version: stored.version,
            seq_no: stored.seq_no,
        };
        (Entry { id, source }, hit)
    });
    let answer = super::search(&RULES, INDEX, &body, kept.collect())?;
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_security_analytics/correlations`: the pairs of findings that belong together.
///
/// # Errors
///
/// 400 for a time that is no number.
#[utoipa::path(
    get,
    path = "/_plugins/_security_analytics/correlations",
    params(
        ("start_timestamp" = Option<i64>, Query, description = "From when on, in milliseconds since 1970; five minutes ago by default."),
        ("end_timestamp" = Option<i64>, Query, description = "Until when; now by default.")
    ),
    responses((status = 200, description = "`findings`: the pairs, each with the rules that put it together."))
)]
pub async fn list(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["start_timestamp", "end_timestamp"])?;
    let now = now_millis();
    let start = params::long(&query, "start_timestamp")?.unwrap_or(now - WINDOW);
    let end = params::long(&query, "end_timestamp")?.unwrap_or(now);
    let api = state.node.alerting.api()?;
    let pairs = kept::find_pairs(&api, &correlation::between(start, end)).await;
    let pairs = pairs.map_err(OpenSearchError::from)?;
    Ok(render::json(&correlation::listed(&pairs), pretty))
}

/// Handles `GET /_plugins/_security_analytics/findings/correlate`: the findings that belong together with one, also
/// through others, those that are closest in time first.
///
/// # Errors
///
/// 400 for a parameter that is missing or cannot be used, 404 without the finding.
#[utoipa::path(
    get,
    path = "/_plugins/_security_analytics/findings/correlate",
    params(
        ("finding" = String, Query, description = "The id of the finding."),
        ("detector_type" = String, Query, description = "The type of the logs of its detector, such as `linux`."),
        ("time_window" = Option<i64>, Query, description = "How far around it to look, in milliseconds; five minutes by default."),
        ("nearby_findings" = Option<i32>, Query, description = "How many pairs to look at, 10 by default.")
    ),
    responses(
        (status = 200, description = "`findings`, each with its `score` between 0 and 1 and the rules."),
        (status = 404, description = "No such finding.")
    )
)]
pub async fn near(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let known = ["finding", "detector_type", "time_window", "nearby_findings"];
    let pretty = checked(&uri, &query, &known)?;
    let needed = |name: &str, called: &str| {
        let value = params::last(&query, name);
        value.ok_or_else(|| OpenSearchError::from(Refusal::bad(format!("Missing {called}"))))
    };
    let id = needed("finding", "finding")?;
    let log_type = needed("detector_type", "detectorType")?;
    let window = params::long(&query, "time_window")?.unwrap_or(WINDOW);
    let count = params::int(&query, "nearby_findings")?.unwrap_or(10);
    let count = usize::try_from(count).ok().filter(|count| *count > 0);
    let count = count.ok_or_else(|| {
        OpenSearchError::from(Refusal::bad("[nearby_findings] must be greater than 0"))
    })?;
    let api = state.node.alerting.api()?;
    let finding = kept::find_findings(&api, &OF_DETECTORS, &correlation::asked(id, log_type)).await;
    let finding = finding.map_err(OpenSearchError::from)?;
    let at = finding["hits"]["hits"][0]["_source"]["timestamp"].as_i64();
    let at = at.ok_or_else(|| {
        let reason = format!("Finding {id} of the type {log_type} is not found");
        OpenSearchError::from(Refusal::new(404, Kind::Status, reason))
    })?;
    let (start, end) = (at.saturating_sub(window), at.saturating_add(window));
    let pairs = kept::find_pairs(&api, &correlation::between(start, end)).await;
    let pairs = pairs.map_err(OpenSearchError::from)?;
    let asked = Near {
        finding: id,
        at,
        count,
    };
    Ok(render::json(&asked.show(&pairs), pretty))
}

/// The rule in `body`, and the user it searches as.
fn requested(
    state: &AppState,
    caller: Option<Extension<Caller>>,
    body: &[u8],
) -> Result<(Rule, Option<User>), OpenSearchError> {
    state.engine.check_since("a correlation rule", SINCE)?;
    let rule = Rule::parse(&parse(body)?)?;
    let user = may_search(state, caller, rule.queries.iter().map(|query| &query.index))?;
    Ok((rule, user))
}

/// Keeps `rule` as `id`, and answers what the API shows. Its version is always 1 there, as in OpenSearch.
async fn keep(
    state: &AppState,
    id: String,
    rule: Rule,
    user: Option<User>,
) -> Result<Value, OpenSearchError> {
    let source = rule.source();
    let answer = json!({"_id": id, "_version": 1, "rule": source});
    change(state, move |kept| put(kept, id, source, user)).await?;
    Ok(answer)
}

fn put(kept: &mut Monitors, id: String, source: Value, user: Option<User>) -> Result<(), Refusal> {
    let before = kept.correlations.get(&id).map(|stored| stored.version);
    if before.is_none() && kept.correlations.len() >= MAX_RULES {
        let reason = format!("There can be at most {MAX_RULES} correlation rules");
        return Err(Refusal::bad(reason));
    }
    let stored = Stored {
        version: before.unwrap_or(0) + 1,
        seq_no: kept.next,
        monitor: source,
        user,
        owners: None,
    };
    kept.next += 1;
    kept.correlations.insert(id, stored);
    Ok(())
}
