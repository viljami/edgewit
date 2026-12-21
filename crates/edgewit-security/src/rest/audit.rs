//! `/_plugins/_security/api/audit` (`AuditApiAction`): `GET /audit` shows the audit configuration, `PUT
//! /audit/config` replaces it, and `PATCH /audit` changes it with JSON Patch on `/config/…`. The body takes `enabled`
//! (a boolean), `audit` and `compliance` (objects); a disabled category must be one the plugin allows on its layer.

use serde_json::{Value, json};

use super::{Reply, patch as json_patch};
use crate::audit::{AuditConfig, Category, config};

/// A change: the new audit configuration and the reply.
pub type Changed = Result<(AuditConfig, Reply), Reply>;

/// The plugin's message for a body it cannot read as an audit configuration.
const NOT_PARSEABLE: &str = "Could not parse content of request.";

/// `GET /api/audit`: `{"_readonly": [], "config": {…}}`. No field is read-only (`static_audit.yml`).
#[must_use]
pub fn get(current: &AuditConfig) -> Reply {
    Reply {
        status: 200,
        body: json!({"_readonly": [], "config": current}),
    }
}

/// `PUT /api/audit/config`: the body is the whole configuration.
///
/// # Errors
///
/// The plugin's 400s for unknown keys, wrong types and bodies that are not an audit configuration.
pub fn put(body: &Value) -> Changed {
    let config = validate(body)?;
    Ok((config, Reply::message(200, "'config' updated.")))
}

/// `PATCH /api/audit`: JSON Patch on `{"config": {…}}`.
///
/// # Errors
///
/// A body that is not a patch, a patch that does not apply, or a result [`put`] would refuse.
pub fn patch(current: &AuditConfig, body: &Value) -> Changed {
    let operations = json_patch::parse(body).map_err(|message| Reply::bad_request(&message))?;
    let mut document = json!({"config": current});
    json_patch::apply(&mut document, &operations)
        .map_err(|message| Reply::bad_request(&message))?;
    let Value::Object(mut document) = document else {
        return Err(Reply::bad_request("Wrong request body"));
    };
    let config = validate(&document.remove("config").unwrap_or(Value::Null))?;
    Ok((config, Reply::message(200, "Resource updated.")))
}

/// Checks a body as `AuditRequestContentValidator` does and reads it.
fn validate(body: &Value) -> Result<AuditConfig, Reply> {
    let Value::Object(content) = body else {
        return Err(Reply::error(NOT_PARSEABLE));
    };
    let invalid: Vec<&str> = content
        .keys()
        .map(String::as_str)
        .filter(|key| !["enabled", "audit", "compliance"].contains(key))
        .collect();
    if !invalid.is_empty() {
        return Err(Reply::invalid_keys(&invalid));
    }
    for (key, value) in content {
        let wrong = if key == "enabled" {
            (!value.is_boolean()).then_some("Boolean expected")
        } else {
            (!value.is_object()).then_some("Object expected")
        };
        if let Some(expected) = wrong {
            return Err(Reply::wrong_datatype(key, expected));
        }
    }
    let config = config::from_value(body.clone()).map_err(|_| Reply::error(NOT_PARSEABLE))?;
    let filter = &config.audit;
    let allowed = |disabled: &std::collections::BTreeSet<Category>, layer: &[Category]| {
        disabled.iter().all(|category| layer.contains(category))
    };
    let both: Vec<Category> = Category::REST
        .into_iter()
        .chain(Category::TRANSPORT)
        .collect();
    if !allowed(&filter.disabled_rest_categories, &Category::REST)
        || !allowed(&filter.disabled_transport_categories, &Category::TRANSPORT)
        || !allowed(&filter.disabled_categories, &both)
    {
        return Err(Reply::error(NOT_PARSEABLE));
    }
    Ok(config)
}

#[cfg(test)]
mod tests;
