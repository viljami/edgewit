//! Cluster settings that open what the roles close: whoever may change the others also needs access to the security API
//! for these (ADR 0514), as in OpenSearch.

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    response::{IntoResponse, Response},
};
use edgewit_core::setting::flatten;
use edgewit_security::Subject;
use serde_json::{Map, Value};

use super::{Layer, api, switches::SENSITIVE};
use crate::error::OpenSearchError;

/// The action that changes cluster settings.
const ACTION: &str = "cluster:admin/settings/update";

/// Gives back `request`, which runs `action`, if `subject` may make it.
///
/// # Errors
///
/// The 403 when it changes one of [`SENSITIVE`] and the subject has no access to the security API.
pub(super) async fn check(
    layer: &Layer,
    subject: &Subject,
    action: &str,
    request: Request,
) -> Result<Request, Response> {
    if action != ACTION || api::has_api_access(layer, subject, None) {
        return Ok(request);
    }
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return Err(OpenSearchError::too_large().into_response());
    };
    if changes(&body) {
        return Err(OpenSearchError::security(format!(
            "User {} does not have permission to update sensitive cluster settings",
            subject.user.name
        ))
        .into_response());
    }
    Ok(Request::from_parts(parts, Body::from(body)))
}

/// Whether `body` changes one of them, also by a `*` that reaches it.
fn changes(body: &[u8]) -> bool {
    // A body that cannot be read changes nothing.
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    ["persistent", "transient"].iter().any(|section| {
        let mut flat = Map::new();
        flatten("", &body[section], &mut flat);
        flat.keys().any(|name| {
            let reached = |setting: &&str| match name.strip_suffix('*') {
                Some(start) => setting.starts_with(start),
                None => *setting == name,
            };
            SENSITIVE.iter().any(reached)
        })
    })
}

#[cfg(test)]
mod tests;
