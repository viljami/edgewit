//! `/_plugins/_security/api/account`: any signed-in internal user reads its own account and changes its own password,
//! after proving the current one.

use serde_json::{Value, json};

use super::{Changed, Reply};
use crate::{SecurityConfig, Subject, password};

/// `GET /api/account`, for a request that asked for the tenant `tenant`.
#[must_use]
pub fn get(config: &SecurityConfig, subject: &Subject, tenant: Option<&str>) -> Reply {
    let user = &subject.user;
    let internal = config.internal_users.get(&user.name);
    Reply {
        status: 200,
        body: json!({
            "user_name": user.name,
            "is_reserved": internal.is_some_and(|internal| internal.reserved),
            "is_hidden": internal.is_some_and(|internal| internal.hidden),
            "is_internal_user": internal.is_some(),
            "user_requested_tenant": tenant,
            "backend_roles": user.backend_roles,
            "custom_attribute_names": attribute_names(subject),
            "tenants": crate::tenants::map(config, subject),
            "roles": subject.roles(),
        }),
    }
}

/// The user's attribute names as OpenSearch lists them: `attr.internal.<name>`.
#[must_use]
pub fn attribute_names(subject: &Subject) -> Vec<String> {
    subject
        .user
        .attributes
        .keys()
        .map(|name| format!("attr.internal.{name}"))
        .collect()
}

/// `PUT /api/account` with `{"current_password", "password"}` (or `"hash"`). Runs bcrypt twice: call it off the async
/// runtime.
///
/// # Errors
///
/// A body without `current_password`, a wrong current password, a reserved or hidden user, or a refused new password.
pub fn change_password(
    config: &SecurityConfig,
    subject: &Subject,
    body: &Value,
    policy: password::Policy,
) -> Changed {
    let name = &subject.user.name;
    let Value::Object(body) = body else {
        return Err(Reply::error("Could not parse content of request."));
    };
    let invalid: Vec<&str> = body
        .keys()
        .map(String::as_str)
        .filter(|key| !["current_password", "password", "hash"].contains(key))
        .collect();
    if !invalid.is_empty() {
        return Err(Reply::invalid_keys(&invalid));
    }
    let Some(current) = body.get("current_password").and_then(Value::as_str) else {
        let mut reply = Reply::error("Invalid configuration");
        reply.body["missing_mandatory_keys"] = json!({"keys": "current_password"});
        return Err(reply);
    };
    let Some(internal) = config.internal_users.get(name) else {
        return Err(Reply::not_found(&format!("user '{name}' not found.")));
    };
    if internal.hidden {
        return Err(Reply::not_found(&format!(
            "Resource '{name}' is not available."
        )));
    }
    if internal.reserved || internal.is_static {
        return Err(Reply::forbidden(&format!("Resource '{name}' is reserved.")));
    }
    if !password::verify(current, &internal.hash) {
        return Err(Reply::bad_request(
            "Could not validate your current password.",
        ));
    }
    let hash = match (
        body.get("password")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty()),
        body.get("hash")
            .and_then(Value::as_str)
            .filter(|h| !h.is_empty()),
    ) {
        (Some(new), _) => {
            policy
                .check(name, new)
                .map_err(|refusal| Reply::error(&refusal.to_string()))?;
            password::hash(new).map_err(|err| Reply::internal(&err))?
        }
        (None, Some(hash)) if password::is_supported(hash) => hash.to_owned(),
        (None, Some(_)) => {
            return Err(Reply::bad_request(
                "hash is not a bcrypt hash ($2a$, $2b$ or $2y$): Edgewit checks only bcrypt",
            ));
        }
        (None, None) => {
            return Err(Reply::bad_request(
                "Both provided password and hash cannot be null/empty.",
            ));
        }
    };
    let mut config = config.clone();
    if let Some(internal) = config.internal_users.get_mut(name) {
        internal.hash = hash;
    }
    Ok((config, Reply::message(200, &format!("'{name}' updated."))))
}

#[cfg(test)]
mod tests;
