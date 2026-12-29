//! What a monitor has to pass before it is kept or run: its indices are there, its user may search them, and its queries
//! can be asked.

use axum::{Extension, http::Method, response::Response};
use edgewit_alerting::{
    Refusal,
    documents::{self, position},
    limits,
    monitor::{Input, Monitor},
    ppl::allowed,
};
use edgewit_core::{catalog::parts, engine::Engine, error::IndexError, id};
use edgewit_security::user::User;
use serde_json::json;

use super::refused;
use crate::{
    alerting::{kept::Lines, parse, ppl},
    error::OpenSearchError,
    internal::{Failed, as_user, send_with},
    security::{Caller, audit::now_millis, on_behalf},
    sm_jobs::encode,
    state::AppState,
};

/// The permission a monitor's user needs on the indices it searches.
const SEARCH: &str = "indices:data/read/search";

/// The monitor in `body`, and the user it searches as.
pub(super) fn requested(
    state: &AppState,
    caller: Option<Extension<Caller>>,
    body: &[u8],
) -> Result<(Monitor, Option<User>), Response> {
    let body = parse(body)?;
    let mut without_id = None;
    let monitor = Monitor::parse(&body, now_millis(), &mut || {
        id::generate().unwrap_or_else(|err| {
            without_id = Some(err.to_string());
            String::new()
        })
    });
    if let Some(reason) = without_id {
        return Err(refused(Refusal::status(500, reason)).into());
    }
    let monitor = monitor.map_err(refused)?;
    if let Some(input) = &monitor.input {
        check_indices(&state.engine, input)?;
    }
    let user = authorized(state, caller, [&monitor])?;
    Ok((monitor, user))
}

/// Refuses what the settings do not allow a monitor. OpenSearch asks this only of one that is kept.
pub(crate) fn check_limits(monitor: &Monitor) -> Result<(), OpenSearchError> {
    let limits = limits::get();
    if let Some(Input::Ppl { query }) = &monitor.input {
        allowed(query, &monitor.triggers, &limits).map_err(refused)?;
    }
    let checked = limits.check_throttles(&monitor.triggers);
    checked
        .and_then(|()| limits.check_count(&monitor.triggers))
        .map_err(refused)
}

/// Refuses names of indices that are not there. A pattern may match nothing yet, and another cluster is asked later.
fn check_indices(engine: &Engine, input: &Input) -> Result<(), OpenSearchError> {
    if let Input::Documents(input) = input {
        return check_watched(engine, &input.indices);
    }
    let is_here = |index: &&String| !index.contains(':') && !index.starts_with('<');
    let here: Vec<&str> = input
        .indices()
        .iter()
        .filter(is_here)
        .map(String::as_str)
        .collect();
    // A monitor of the cluster names none.
    for part in parts(&here.join(",")).filter(|part| !part.text.is_empty()) {
        let resolved = engine.catalog().resolve(part.text);
        resolved.map_err(|err| not_there(err.reason))?;
    }
    Ok(())
}

/// Refuses what a document-level monitor cannot look at: patterns, and names that are not in this cluster.
pub(crate) fn check_watched(engine: &Engine, indices: &[String]) -> Result<(), OpenSearchError> {
    engine.check_since("a doc_level_monitor", documents::SINCE)?;
    let is_pattern = |index: &String| {
        index.contains('*') || index.starts_with('<') || index == "_all" || index.is_empty()
    };
    if indices.iter().any(is_pattern) {
        let reason = "Index patterns are not supported for doc level monitors.";
        return Err(IndexError::validation(reason).into());
    }
    for index in indices {
        engine.catalog().resolve(index).map_err(|err| {
            not_there(err.reason).saying(format!("Configured indices are not found: [{index}]"))
        })?;
    }
    Ok(())
}

fn not_there(reason: String) -> OpenSearchError {
    refused(Refusal {
        status: 404,
        cause: "org.opensearch.index.IndexNotFoundException",
        reason,
    })
}

/// Refuses a monitor whose queries cannot be asked. OpenSearch keeps a document-level one, and the query finds nothing.
pub(super) async fn queries(
    state: &AppState,
    monitor: &Monitor,
    user: Option<&User>,
) -> Result<(), OpenSearchError> {
    let Some(Input::Documents(input)) = &monitor.input else {
        return ppl::check(state, monitor, user).await;
    };
    if input.queries.is_empty() {
        return Ok(());
    }
    let api = state.node.alerting.api()?;
    let (api, extensions) = as_user(&state.node, &api, user, "monitor").map_err(failed)?;
    let indices: Vec<String> = input.indices.iter().map(|index| encode(index)).collect();
    let path = format!("/{}/_search", indices.join(","));
    let body = json!({"size": 0, "query": input.query()});
    let answer = send_with(api, Method::POST, &path, Some(&body), extensions).await;
    answer.map(drop).map_err(failed)
}

/// Notes from where on the document-level monitor `id` looks at its indices, but at those of `before`: the documents that
/// are there now are none of its business.
pub(crate) async fn begin(
    state: &AppState,
    id: &str,
    monitor: &Monitor,
    before: &[String],
) -> Result<(), OpenSearchError> {
    let Some(Input::Documents(input)) = &monitor.input else {
        return Ok(());
    };
    let new = input.indices.iter().filter(|name| !before.contains(name));
    let new: Vec<String> = new.cloned().collect();
    if new.is_empty() {
        return Ok(());
    }
    let api = state.node.alerting.api()?;
    let begun = crate::alerting::documents::begin(&api, &state.engine, id, &new).await;
    begun.map_err(failed)
}

/// Forgets how far each of `readers` looked: monitors, and those of workflows.
pub(crate) async fn forget(state: &AppState, readers: &[String]) -> Result<(), OpenSearchError> {
    if state.engine.catalog().get(position::INDEX).is_none() {
        return Ok(());
    }
    let api = state.node.alerting.api()?;
    let mut lines = Lines::default();
    for reader in readers {
        lines.no_positions(reader);
    }
    lines.write(&api, &state.engine).await.map_err(failed)
}

fn failed(failed: Failed) -> OpenSearchError {
    refused(Refusal::status(failed.status, failed.reason))
}

/// The caller, who has to be allowed to search what `monitors` do. None when security is off.
pub(crate) fn authorized<'a>(
    state: &AppState,
    caller: Option<Extension<Caller>>,
    monitors: impl IntoIterator<Item = &'a Monitor>,
) -> Result<Option<User>, OpenSearchError> {
    let indices = monitors.into_iter().flat_map(Monitor::indices);
    may_search(state, caller, indices)
}

/// The caller, who has to be allowed to search `indices`. None when security is off.
pub(crate) fn may_search<'a>(
    state: &AppState,
    caller: Option<Extension<Caller>>,
    indices: impl IntoIterator<Item = &'a String>,
) -> Result<Option<User>, OpenSearchError> {
    let forwarder = &state.node.forwarder;
    if !forwarder.secured {
        return Ok(None);
    }
    let user = caller.map(|caller| caller.0.0.user.clone());
    let (Some(layer), Some(user)) = (forwarder.security.get(), user) else {
        return Err(OpenSearchError::security(
            "a monitor needs the user who writes it, sign in",
        ));
    };
    for index in indices.into_iter().filter(|index| !index.contains(':')) {
        on_behalf::allowed(layer, user.clone(), SEARCH, index)?;
    }
    Ok(Some(user))
}
