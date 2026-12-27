//! The API of the Sigma rules: `_plugins/_security_analytics/rules`.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_find::{Entry, Finder};
use edgewit_siem::{Kind, Refusal, detector::Detector};
use edgewit_sigma::{log_type, rule::Rule};
use serde_json::{Value, json};

use super::{Hit, Params, change, checked, needs_search, new_id};
use crate::{
    alerting::store::{self, Monitors, StoredRule},
    error::OpenSearchError,
    params, render,
    state::AppState,
};

/// The most rules there can be.
const MAX_RULES: usize = 5000;

/// The index that OpenSearch keeps rules in, which its answers name.
const INDEX: &str = ".opensearch-sap-custom-rules-config";

/// How a search looks through the rules.
const RULES: Finder = Finder {
    what: "rules",
    prefix: "rule.",
    words: &["title", "description", "author"],
};

/// Handles `POST /_plugins/_security_analytics/rules`: adds the Sigma rule in the body, which is YAML.
///
/// # Errors
///
/// 400 for a rule that cannot be used, or without its `category`.
#[utoipa::path(
    post,
    path = "/_plugins/_security_analytics/rules",
    request_body(content = String, content_type = "application/yaml", description = "The Sigma rule."),
    params(("category" = String, Query, description = "The type of the logs that it is about, such as `linux`.")),
    responses(
        (status = 201, description = "The rule, with its `_id`."),
        (status = 400, description = "A rule that cannot be used.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["category", "refresh"])?;
    let (log_type, text, rule) = requested(&query, &body)?;
    let id = new_id()?;
    let shown = rule.render(&log_type, &text);
    let answer = change(&state, move |kept| {
        put(kept, &id, 1, (log_type, text))?;
        Ok(json!({"_id": id, "_version": 1, "rule": shown}))
    })
    .await?;
    let mut response = render::json(&answer, pretty);
    *response.status_mut() = StatusCode::CREATED;
    Ok(response)
}

/// Handles `PUT /_plugins/_security_analytics/rules/{id}`: replaces a rule, or makes one with this id.
///
/// # Errors
///
/// Those of `POST`; 400 while a detector uses the rule, unless it is `forced`.
#[utoipa::path(
    put,
    path = "/_plugins/_security_analytics/rules/{id}",
    request_body(content = String, content_type = "application/yaml", description = "The Sigma rule."),
    params(
        ("id" = String, Path, description = "The rule."),
        ("category" = String, Query, description = "The type of the logs that it is about, such as `linux`."),
        ("forced" = Option<bool>, Query, description = "Whether to replace a rule that detectors use.")
    ),
    responses(
        (status = 200, description = "The rule."),
        (status = 400, description = "A rule that cannot be used, or one that a detector uses.")
    )
)]
pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["category", "forced", "refresh"])?;
    let is_forced = params::boolean(&query, "forced")?.unwrap_or(false);
    let (log_type, text, rule) = requested(&query, &body)?;
    let shown = rule.render(&log_type, &text);
    let answer = change(&state, move |kept| {
        let users = users(kept, &id);
        if !users.is_empty() && !is_forced {
            let reason = format!(
                "Rule with id {id} is actively used by detectors. Update can be forced by setting forced flag to true"
            );
            return Err(Refusal::new(400, Kind::Wrapped, reason));
        }
        let version = kept.rules.get(&id).map_or(1, |rule| rule.version + 1);
        put(kept, &id, version, (log_type, text))?;
        // So that the job reads them again.
        for user in users {
            touch(kept, &user, |_| {})?;
        }
        Ok(json!({"_id": id, "_version": version, "rule": shown}))
    })
    .await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `DELETE /_plugins/_security_analytics/rules/{id}`.
///
/// # Errors
///
/// 404 without the id; 400 while a detector uses the rule, unless it is `forced`.
#[utoipa::path(
    delete,
    path = "/_plugins/_security_analytics/rules/{id}",
    params(
        ("id" = String, Path, description = "The rule."),
        ("forced" = Option<bool>, Query, description = "Whether to take a rule away from the detectors that use it.")
    ),
    responses(
        (status = 200, description = "`_id` and `_version`."),
        (status = 400, description = "A detector uses it."),
        (status = 404, description = "No such rule.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["forced", "refresh"])?;
    let is_forced = params::boolean(&query, "forced")?.unwrap_or(false);
    let answer = change(&state, move |kept| {
        let users = users(kept, &id);
        let Some(rule) = kept.rules.get(&id) else {
            let reason = format!("Rule with {id} is not found");
            return Err(Refusal::new(404, Kind::Status, reason));
        };
        let version = rule.version;
        if !users.is_empty() && !is_forced {
            let reason = format!(
                "Rule with id {id} is actively used by detectors. Deletion can be forced by setting forced flag to true"
            );
            return Err(Refusal::new(400, Kind::Status, reason));
        }
        kept.rules.remove(&id);
        kept.next += 1;
        for user in users {
            touch(kept, &user, |detector| {
                detector.rules.retain(|rule| *rule != id);
            })?;
        }
        Ok(json!({"_id": id, "_version": version}))
    })
    .await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_security_analytics/rules/_search`: finds rules with a query over their fields.
///
/// # Errors
///
/// 400 for a query that is not supported here.
#[utoipa::path(
    post,
    path = "/_plugins/_security_analytics/rules/_search",
    params(("pre_packaged" = Option<bool>, Query, description = "Whether to look through the rules that come with the server, as by default. Edgewit has none.")),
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
    let pretty = checked(&uri, &query, &["pre_packaged"])?;
    let is_own = params::boolean(&query, "pre_packaged")? == Some(false);
    needs_search(&body)?;
    let mut kept = Vec::new();
    if is_own {
        for (id, stored) in store::read(&state).await?.rules {
            let rule = read(&stored.text, &stored.log_type).map_err(OpenSearchError::from)?;
            let source = rule.source(&stored.log_type, &stored.text);
            let hit = Hit {
                version: stored.version,
                seq_no: stored.seq_no,
            };
            kept.push((Entry { id, source }, hit));
        }
    }
    let answer = super::search(&RULES, INDEX, &body, kept)?;
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_security_analytics/rules/categories`: the types of logs that rules can be about.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_security_analytics/rules/categories",
    responses((status = 200, description = "`rule_categories`, each with its `key` and `display_name`."))
)]
pub async fn categories(uri: Uri, Query(query): Query<Params>) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let names = log_type::names().map(|name| json!({"key": name, "display_name": name}));
    let answer = json!({"rule_categories": names.collect::<Value>()});
    Ok(render::json(&answer, pretty))
}

/// The rule that `text` writes, for logs of the type `log_type`.
pub(super) fn read(text: &str, log_type: &str) -> Result<Rule, Refusal> {
    let Some(common) = log_type::fields(log_type) else {
        let reason = format!("Invalid rule category {log_type}");
        return Err(Refusal::new(400, Kind::Wrapped, reason));
    };
    Ok(Rule::parse(text, common)?)
}

/// The type of the logs, the text and the rule of a request.
fn requested(query: &Params, body: &[u8]) -> Result<(String, String, Rule), OpenSearchError> {
    let log_type = params::last(query, "category");
    let log_type = log_type.ok_or_else(|| Refusal::bad("Missing category"))?;
    let log_type = log_type.to_lowercase();
    let text = String::from_utf8_lossy(body).into_owned();
    let rule = read(&text, &log_type)?;
    Ok((log_type, text, rule))
}

/// Keeps a rule as the `version` of `id`.
fn put(
    kept: &mut Monitors,
    id: &str,
    version: u64,
    (log_type, text): (String, String),
) -> Result<(), Refusal> {
    if kept.rules.len() >= MAX_RULES && !kept.rules.contains_key(id) {
        let reason = format!("There can be at most {MAX_RULES} rules");
        return Err(Refusal::bad(reason));
    }
    let rule = StoredRule {
        version,
        seq_no: kept.next,
        log_type,
        text,
    };
    kept.next += 1;
    kept.rules.insert(id.to_owned(), rule);
    Ok(())
}

/// The ids of the detectors that use the rule `id`.
fn users(kept: &Monitors, id: &str) -> Vec<String> {
    let detectors = kept.detectors.iter().filter(|(_, stored)| {
        let detector = Detector::read(&stored.monitor);
        detector.is_ok_and(|detector| detector.rules.iter().any(|rule| rule == id))
    });
    detectors.map(|(id, _)| id.clone()).collect()
}

/// Changes the detector `id`.
fn touch(kept: &mut Monitors, id: &str, edit: impl FnOnce(&mut Detector)) -> Result<(), Refusal> {
    if let Some(stored) = kept.detectors.get_mut(id) {
        let mut detector = Detector::read(&stored.monitor)?;
        edit(&mut detector);
        stored.monitor = detector.source();
        stored.version += 1;
        stored.seq_no = kept.next;
        kept.next += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
