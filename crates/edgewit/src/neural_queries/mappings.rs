//! Mappings with `semantic` fields (ADR 0510). Before a request for a new index, for new fields or for a template is read,
//! each of these fields gets its model, and the object for what that model makes of its texts.

use std::{collections::BTreeMap, sync::Arc};

use axum::{
    Extension, Router,
    body::to_bytes,
    extract::{Request, State},
    http::{Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    error::IndexError,
    ingest::models::{Models, Wish},
    mapping::semantic::{
        Model,
        request::{Fields, unknown_model},
    },
};
use edgewit_security::Subject;
use serde_json::Value;

use super::fields::Context;
use crate::{error::OpenSearchError, ml::asked, security::Caller};

/// What a body has that this module changes.
const KEY: &[u8] = b"\"semantic\"";

/// The first version whose nodes know these fields, or the one before it.
const SINCE: (u64, u64) = (37, 6);

/// `router` behind this module. Users and roles, who say which models may be read, go outside it.
pub fn layer(router: Router, context: Arc<Context>) -> Router {
    Router::new()
        .fallback_service(router)
        .layer(middleware::from_fn_with_state(context, take))
}

/// Where the mappings are in the body of a request to `path`; `None` for a request without any.
fn place(method: &Method, path: &str) -> Option<&'static [&'static str]> {
    let is_put = method == Method::PUT;
    if !is_put && method != Method::POST {
        return None;
    }
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    match segments.as_slice() {
        ["_index_template" | "_component_template", name] if !name.starts_with('_') => {
            Some(&["template", "mappings"])
        }
        ["_template", _] => Some(&["mappings"]),
        [_, "_mapping" | "_mappings"] | ["_mapping" | "_mappings", _] => Some(&[]),
        [name] if is_put && !name.starts_with('_') => Some(&["mappings"]),
        _ => None,
    }
}

async fn take(
    State(context): State<Arc<Context>>,
    caller: Option<Extension<Caller>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(place) = place(request.method(), request.uri().path()) else {
        return next.run(request).await;
    };
    let (mut parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let has_any = body.windows(KEY.len()).any(|part| part == KEY);
    // A body that cannot be read is refused where it is needed.
    let given = has_any.then(|| serde_json::from_slice::<Value>(&body).ok());
    let Some(mut given) = given.flatten() else {
        return next.run(Request::from_parts(parts, body.into())).await;
    };
    let caller = caller.as_ref().map(|caller| &*caller.0.0);
    if let Some(mappings) = within(&mut given, place)
        && let Err(refused) = complete(mappings, (&context, caller)).await
    {
        return OpenSearchError::from(refused).into_response();
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    next.run(Request::from_parts(parts, given.to_string().into()))
        .await
}

fn within<'a>(given: &'a mut Value, place: &[&str]) -> Option<&'a mut Value> {
    place
        .iter()
        .try_fold(given, |value, name| value.get_mut(*name))
}

/// Gives the `semantic` fields of `mappings` what they need, as far as `caller` may read the models.
async fn complete(
    mappings: &mut Value,
    (context, caller): (&Context, Option<&Subject>),
) -> Result<(), IndexError> {
    let node = &*context.node;
    let fields = Fields::of(mappings, &|setting| node.settings.get(setting))?;
    let ids = fields.models();
    if !ids.is_empty() {
        context.engine.check_since("a [semantic] field", SINCE)?;
    }
    let mut models = Models::default();
    for id in &ids {
        // Nothing is known yet: this only says what to ask.
        let _ = models.answers(id, Wish::Facts, &[""], 1);
    }
    asked::ask(node, &mut models, caller).await;
    let mut known = BTreeMap::new();
    for id in ids {
        let facts = models.answers(&id, Wish::Facts, &[""], 1);
        let facts = facts.map_err(|refused| unknown_model(&id, &refused.reason))?;
        let facts = facts.into_iter().flatten().next().unwrap_or_default();
        known.insert(id.clone(), Model::read(&id, &facts));
    }
    fields.complete(mappings, &known)
}

#[cfg(test)]
mod tests;
