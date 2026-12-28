//! Forwarding an index to a central OpenSearch (ADR 0129): `_edgewit/_forward`, an API of Edgewit's own. A rule names
//! the indices and a target from the configuration ([`target`]); the job ([`run`]) follows their change feed (ADR 0074)
//! and sends each change with `_bulk`.

pub mod bulk;
pub mod run;
pub mod store;
pub mod target;

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::error::{ErrorKind, IndexError};
use serde::Deserialize;
use serde_json::json;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    cluster::ccs::RemoteUser,
    documented,
    error::OpenSearchError,
    indices::blocking,
    params, render,
    security::{self, Caller, Layer},
    state::AppState,
};
use store::{INDEX, OnError, Rule, Rules};

/// The permission a rule's user needs on the indices it forwards: that of the change feed.
const CHANGES: &str = "indices:data/read/changes";

/// Where the paths of the rules start.
pub(crate) const PATH: &str = "/_edgewit/_forward";

/// What a refusal calls the request.
const WHAT: &str = "Forwarding an index";

/// The operations in one `_bulk` when the rule does not say.
const BATCH_SIZE: usize = 1000;
const MAX_BATCH_SIZE: usize = 10_000;

/// What forwarding needs of the node.
#[derive(Default)]
pub struct Forwarder {
    pub targets: target::Targets,
    /// Whether security is on, so that a rule's user is checked.
    pub secured: bool,
    /// Set once the users and roles are loaded.
    pub security: OnceLock<Arc<Layer>>,
    file: Mutex<()>,
}

impl std::fmt::Debug for Forwarder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Forwarder").finish_non_exhaustive()
    }
}

impl Forwarder {
    /// The forwarder `config` describes.
    ///
    /// # Errors
    ///
    /// Those of [`target::Targets::new`].
    pub fn new(config: &crate::config::Config) -> Result<Self, String> {
        Ok(Self {
            targets: target::Targets::new(&config.forward)?,
            secured: config.security.enabled,
            ..Self::default()
        })
    }

    /// The forwarder of a node with security.
    #[cfg(test)]
    pub(crate) fn with_security() -> Self {
        Self {
            secured: true,
            ..Self::default()
        }
    }

    /// Held while `forward.json` is read and replaced, by the API and by the job.
    fn lock(&self) -> MutexGuard<'_, ()> {
        self.file.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::GET], routes!(list)))
        .routes(documented(
            &[Method::GET, Method::PUT, Method::DELETE],
            routes!(get, put, delete),
        ))
        .routes(documented(&[Method::POST], routes!(pause)))
        .routes(documented(&[Method::POST], routes!(resume)))
}

/// The body of a rule.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    index: String,
    target: String,
    target_index: Option<String>,
    batch_size: Option<usize>,
    #[serde(default)]
    on_error: OnError,
}

/// Handles `PUT /_edgewit/_forward/{name}`: creates a rule, or replaces it. Its indices go on where they were unless
/// the target or `target_index` changed.
///
/// # Errors
///
/// 400 for a bad name or body, or a target that is not configured; 403 when the user may not read the indices.
#[utoipa::path(
    put,
    path = "/_edgewit/_forward/{name}",
    params(("name" = String, Path, description = "The rule: lowercase letters, digits, `_` and `-`.")),
    responses(
        (status = 200, description = "`acknowledged`."),
        (status = 400, description = "A bad name or body, or a target that is not configured.")
    )
)]
pub async fn put(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let mut rule = parse(&name, &body)?;
    let forwarder = &state.node.forwarder;
    if forwarder.targets.get(&rule.target).is_none() {
        return Err(OpenSearchError::illegal_argument(format!(
            "no target [{}] is configured: set forward.targets.{}.url",
            rule.target, rule.target
        ))
        .into());
    }
    rule.user = caller.map(|caller| RemoteUser::of(&caller.0.0.user));
    if forwarder.secured {
        let (Some(layer), Some(user)) = (forwarder.security.get(), &rule.user) else {
            return Err(
                OpenSearchError::security("a rule needs the user who writes it, sign in").into(),
            );
        };
        security::on_behalf::check(layer, user, CHANGES, &rule.index, WHAT)?;
    }
    change(&state, &uri, &query, move |rules| {
        if let Some(old) = rules.remove(&name) {
            rule.generation = old.generation + 1;
            if (&old.target, &old.target_index) == (&rule.target, &rule.target_index) {
                rule.indices = old.indices;
                start_again(&mut rule);
            }
        }
        rules.insert(name, rule);
        Ok(())
    })
    .await
}

/// Clears what stopped the indices of `rule`. One whose feed had expired is read from the start.
fn start_again(rule: &mut Rule) {
    for progress in rule.indices.values_mut() {
        if let Some(error) = progress.error.take()
            && error.state == store::State::Stopped
            && error.kind == run::EXPIRED
        {
            progress.cursor = None;
            progress.terms.clear();
        }
    }
}

/// The rule `body` describes.
fn parse(name: &str, body: &[u8]) -> Result<Rule, OpenSearchError> {
    if !crate::config::forward::valid_name(name) {
        return Err(OpenSearchError::illegal_argument(format!(
            "invalid rule name [{name}]: use lowercase letters, digits, _ and -"
        )));
    }
    let body: Body = serde_json::from_slice(body).map_err(|err| {
        OpenSearchError::illegal_argument(format!("Failed to parse the forwarding rule: {err}"))
    })?;
    let refuse = |reason: &str| Err(OpenSearchError::illegal_argument(reason));
    if body.index.is_empty() || body.index.contains(',') || body.index == "_all" {
        return refuse("[index] must be one index name or one wildcard pattern");
    }
    let target_index = body.target_index.unwrap_or_else(|| INDEX.to_owned());
    if body.index.contains('*') && !target_index.contains(INDEX) {
        return refuse(
            "[target_index] must contain {index} when [index] is a pattern, so that each index gets its own",
        );
    }
    let batch_size = body.batch_size.unwrap_or(BATCH_SIZE);
    if !(1..=MAX_BATCH_SIZE).contains(&batch_size) {
        return refuse("[batch_size] must be a number from 1 to 10000");
    }
    Ok(Rule {
        index: body.index,
        target: body.target,
        target_index,
        batch_size,
        on_error: body.on_error,
        paused: false,
        user: None,
        generation: 1,
        indices: std::collections::BTreeMap::new(),
    })
}

/// Handles `GET /_edgewit/_forward`: every rule with its status.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_edgewit/_forward",
    responses((status = 200, description = "`forwards`: each rule, its `status`, `lag` and `indices`."))
)]
pub async fn list(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let rules = load(&state)?;
    let shown: Vec<_> = rules
        .iter()
        .map(|(name, rule)| store::render(name, rule))
        .collect();
    Ok(render::json(&json!({"forwards": shown}), pretty))
}

/// Handles `GET /_edgewit/_forward/{name}`: one rule with its status.
///
/// # Errors
///
/// 404 for a missing rule.
#[utoipa::path(
    get,
    path = "/_edgewit/_forward/{name}",
    params(("name" = String, Path, description = "The rule.")),
    responses(
        (status = 200, description = "The rule, its `status`, `lag` and `indices`."),
        (status = 404, description = "No such rule.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let rules = load(&state)?;
    let rule = rules
        .get(&name)
        .ok_or_else(|| OpenSearchError::from(missing(&name)))?;
    Ok(render::json(&store::render(&name, rule), pretty))
}

/// Handles `DELETE /_edgewit/_forward/{name}`: removes a rule. The target keeps its documents.
///
/// # Errors
///
/// 404 for a missing rule.
#[utoipa::path(
    delete,
    path = "/_edgewit/_forward/{name}",
    params(("name" = String, Path, description = "The rule.")),
    responses(
        (status = 200, description = "`acknowledged`."),
        (status = 404, description = "No such rule.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    change(&state, &uri, &query, move |rules| {
        rules
            .remove(&name)
            .map(|_| ())
            .ok_or_else(|| missing(&name))
    })
    .await
}

/// Handles `POST /_edgewit/_forward/{name}/_pause`: stops a rule where it is.
///
/// # Errors
///
/// 404 for a missing rule.
#[utoipa::path(
    post,
    path = "/_edgewit/_forward/{name}/_pause",
    params(("name" = String, Path, description = "The rule.")),
    responses(
        (status = 200, description = "`acknowledged`, also for a paused rule."),
        (status = 404, description = "No such rule.")
    )
)]
pub async fn pause(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    edit(&state, name, &uri, &query, |rule| rule.paused = true).await
}

/// Handles `POST /_edgewit/_forward/{name}/_resume`: starts a paused rule, and the indices that an error stopped, where
/// they were. An index whose feed has expired is read from the start.
///
/// # Errors
///
/// 404 for a missing rule.
#[utoipa::path(
    post,
    path = "/_edgewit/_forward/{name}/_resume",
    params(("name" = String, Path, description = "The rule.")),
    responses(
        (status = 200, description = "`acknowledged`, also for a running rule."),
        (status = 404, description = "No such rule.")
    )
)]
pub async fn resume(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    edit(&state, name, &uri, &query, |rule| {
        rule.paused = false;
        start_again(rule);
    })
    .await
}

/// Applies `edit` to rule `name`, with a new generation.
async fn edit(
    state: &AppState,
    name: String,
    uri: &Uri,
    query: &[(String, String)],
    edit: impl FnOnce(&mut Rule) + Send + 'static,
) -> Result<Response, Response> {
    change(state, uri, query, move |rules| {
        let rule = rules.get_mut(&name).ok_or_else(|| missing(&name))?;
        edit(rule);
        rule.generation += 1;
        Ok(())
    })
    .await
}

/// Applies `edit` to the rules and stores them.
async fn change(
    state: &AppState,
    uri: &Uri,
    query: &[(String, String)],
    edit: impl FnOnce(&mut Rules) -> Result<(), IndexError> + Send + 'static,
) -> Result<Response, Response> {
    params::check(uri, query, &["cluster_manager_timeout"])?;
    let pretty = render::is_pretty(query)?;
    let node = Arc::clone(&state.node);
    blocking(move || {
        let _file = node.forwarder.lock();
        let mut rules = store::load(&node.data_dir)?;
        edit(&mut rules)?;
        Ok(store::save(&node.data_dir, &rules)?)
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

fn load(state: &AppState) -> Result<Rules, OpenSearchError> {
    store::load(&state.node.data_dir).map_err(|err| OpenSearchError::from(IndexError::from(err)))
}

fn missing(name: &str) -> IndexError {
    IndexError::of(
        ErrorKind::ResourceNotFoundException,
        format!("no forwarding rule [{name}]"),
    )
}

#[cfg(test)]
mod tests;
