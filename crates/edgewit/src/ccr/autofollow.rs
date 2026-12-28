//! Auto-follow rules (ADR 0089): `POST` and `DELETE /_plugins/_replication/_autofollow` add and remove a rule, and
//! `GET /_plugins/_replication/autofollow_stats` says what the rules did, as OpenSearch's replication plugin answers
//! them. [`super::watch`] puts the rules to work.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/replication-plugin/auto-follow/>

use axum::{
    Extension,
    body::Bytes,
    extract::{Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::error::{ErrorKind, IndexError};
use serde_json::{Value, json};

use super::{
    in_cluster, no_such_remote,
    rules::{self, LEADER_INDEX, Rule},
    settings,
};
use crate::{
    cluster::ccs::RemoteUser, error::OpenSearchError, indices::blocking, params, remote, render,
    security::Caller, state::AppState,
};

/// The characters OpenSearch's `Strings.INVALID_FILENAME_CHARS` holds, in the order its messages list them.
const INVALID: [char; 10] = [' ', '"', '*', '\\', '<', '|', ',', '>', '/', '?'];

/// The longest index name, in bytes.
const MAX_NAME_BYTES: usize = 255;

/// Handles `POST /_plugins/_replication/_autofollow`: adds a rule.
///
/// # Errors
///
/// 400 outside a cluster, for a body the plugin refuses or a rule that exists; 404 for a missing remote cluster.
#[utoipa::path(
    post,
    path = "/_plugins/_replication/_autofollow",
    responses((status = 200, description = "`acknowledged`."))
)]
pub async fn add(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["cluster_manager_timeout"])?;
    let pretty = render::is_pretty(&query)?;
    let cluster = in_cluster(state.cluster.as_ref())?;
    let mut rule = parse(&body, &Method::POST)?;
    if !remote::configured(&cluster.settings.flat()).contains_key(&rule.leader_alias) {
        return Err(no_such_remote(&rule.leader_alias));
    }
    rule.user = caller.map(|caller| RemoteUser::of(&caller.0.0.user));
    let dir = state.node.data_dir.clone();
    blocking(move || {
        let mut all = rules::load(&dir)?;
        if all
            .iter()
            .any(|old| old.leader_alias == rule.leader_alias && old.name == rule.name)
        {
            return Err(IndexError::of(
                ErrorKind::ResourceAlreadyExistsException,
                "Exisiting autofollow replication rule cannot be recreated/updated",
            ));
        }
        all.push(rule);
        Ok(rules::save(&dir, &all)?)
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `DELETE /_plugins/_replication/_autofollow`: removes a rule; the followers it started go on.
///
/// # Errors
///
/// 400 outside a cluster or for a body the plugin refuses.
#[utoipa::path(
    delete,
    path = "/_plugins/_replication/_autofollow",
    responses((status = 200, description = "`acknowledged`, also for a rule that does not exist."))
)]
pub async fn remove(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["cluster_manager_timeout"])?;
    let pretty = render::is_pretty(&query)?;
    in_cluster(state.cluster.as_ref())?;
    let rule = parse(&body, &Method::DELETE)?;
    let dir = state.node.data_dir.clone();
    blocking(move || {
        let mut all = rules::load(&dir)?;
        all.retain(|old| old.leader_alias != rule.leader_alias || old.name != rule.name);
        Ok(rules::save(&dir, &all)?)
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `GET /_plugins/_replication/autofollow_stats`, on the cluster manager.
///
/// # Errors
///
/// 400 for a bad parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_replication/autofollow_stats",
    responses((status = 200, description = "The rules' totals, then each rule's `autofollow_stats`."))
)]
pub async fn stats(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let rules = rules::load(&state.node.data_dir)
        .map_err(|err| OpenSearchError::from(IndexError::from(err)))?;
    let body = match &state.cluster {
        Some(cluster) => cluster.autofollow.render(&rules),
        None => crate::ccr::watch::Stats::default().render(&[]),
    };
    Ok(render::json(&body, pretty))
}

/// The rule a body names, with the plugin's validation failures for `method`.
fn parse(body: &[u8], method: &Method) -> Result<Rule, OpenSearchError> {
    let body: Value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(body).map_err(|err| {
            OpenSearchError::from(IndexError::of(
                ErrorKind::JsonParseException,
                err.to_string(),
            ))
        })?
    };
    let field = |name: &str| body.get(name).and_then(Value::as_str).map(str::to_owned);
    let (alias, name) = (field("leader_alias"), field("name"));
    let (pattern, follower) = (field("pattern"), field("follower_index_pattern"));
    let (Some(alias), Some(name)) = (alias, name) else {
        return Err(failures(&["Missing connection or name in the request".to_owned()]).into());
    };
    let mut errors = name_failures(&name);
    if let Some(roles) = body.get("use_roles")
        && (roles.get("leader_cluster_role").is_none()
            || roles.get("follower_cluster_role").is_none())
    {
        errors.push("Need roles for leader_cluster_role and follower_cluster_role".to_owned());
    }
    if *method == Method::DELETE {
        if pattern.is_some() {
            errors.push("Unexpected pattern".to_owned());
        }
        if follower.is_some() {
            errors.push("Unexpected follower_index_pattern for remove action".to_owned());
        }
    } else {
        match &pattern {
            None => errors.push("Missing pattern".to_owned()),
            Some(pattern) => errors.extend(pattern_failures(pattern)),
        }
        if let Some(follower) = &follower {
            if !follower.contains(LEADER_INDEX) {
                errors.push(format!(
                    "follower_index_pattern must contain the {LEADER_INDEX} placeholder"
                ));
            }
            errors.extend(name_failures(&follower.replace(LEADER_INDEX, "sample")));
        }
    }
    if !errors.is_empty() {
        return Err(failures(&errors).into());
    }
    Ok(Rule {
        leader_alias: alias,
        name,
        pattern: pattern.unwrap_or_default(),
        follower_index_pattern: follower,
        user: None,
        settings: settings::of_body(&body)?,
    })
}

/// OpenSearch's `action_request_validation_exception` listing `errors`.
fn failures(errors: &[String]) -> IndexError {
    let listed: Vec<String> = errors
        .iter()
        .enumerate()
        .map(|(at, error)| format!("{}: {error};", at + 1))
        .collect();
    IndexError::of(
        ErrorKind::ActionRequestValidationException,
        format!("Validation Failed: {}", listed.concat()),
    )
}

fn invalid_chars() -> String {
    let listed: Vec<String> = INVALID.iter().map(char::to_string).collect();
    format!("[{}]", listed.join(", "))
}

/// The plugin's failures for a rule name, or a follower name.
fn name_failures(name: &str) -> Vec<String> {
    let mut errors = Vec::new();
    if name.to_lowercase() != name {
        errors.push(format!("Value {name} must be lowercase"));
    }
    if name.contains(INVALID) {
        errors.push(format!(
            "Value {name} must not contain the following characters {}",
            invalid_chars()
        ));
    }
    if name.contains(['#', ':']) {
        errors.push(format!("Value {name} must not contain '#' or ':'"));
    }
    if name == "." || name == ".." {
        errors.push(format!("Value {name} must not be '.' or '..'"));
    }
    if name.starts_with(['_', '-', '+']) {
        errors.push(format!(
            "Value {name} must not start with '_' or '-' or '+'"
        ));
    }
    if name.len() > MAX_NAME_BYTES {
        errors.push(format!(
            "Value {name} must not be longer than {MAX_NAME_BYTES} bytes"
        ));
    }
    errors
}

/// The plugin's failures for a pattern of leader indices.
fn pattern_failures(pattern: &str) -> Vec<String> {
    let mut errors = Vec::new();
    if pattern.contains(|c: char| c != '*' && INVALID.contains(&c)) {
        errors.push(format!(
            "Autofollow pattern: {pattern} must not contain the following characters {}",
            invalid_chars()
        ));
    }
    if pattern.is_empty() {
        errors.push(format!("Autofollow pattern: {pattern} must not be empty"));
    }
    if pattern.contains(['#', ':']) {
        errors.push(format!(
            "Autofollow pattern: {pattern} must not contain '#' or ':'"
        ));
    }
    if pattern.starts_with(['_', '-']) {
        errors.push(format!(
            "Autofollow pattern: {pattern} must not start with '_' or '-'"
        ));
    }
    errors
}

#[cfg(test)]
mod tests;
