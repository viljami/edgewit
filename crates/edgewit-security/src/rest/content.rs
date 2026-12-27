//! Checking the body of a PUT, or an entry a PATCH produces, as OpenSearch's `RequestContentValidator` and each
//! endpoint's validator do: allowed keys and their types, then what each kind needs (a password policy, roles that
//! exist, no self-referencing action group, …). The result is the entry as it is stored.

use serde_json::{Map, Value};

use super::{Reply, service};
use crate::{
    model::{Kind, Role, SecurityConfig},
    password::{self, Policy},
    privileges::REST_ADMIN,
    validate,
};

/// What checking an entry needs to know.
pub struct Context<'a> {
    pub kind: Kind,
    pub name: &'a str,
    /// Whether the caller has the endpoint's `restapi:admin/…` permission: only then may it set `hidden` and
    /// `reserved`, or name hidden roles.
    pub admin: bool,
    pub config: &'a SecurityConfig,
    /// The entry as stored now, if it exists.
    pub existing: Option<&'a Value>,
    pub policy: Policy,
}

#[derive(Clone, Copy)]
enum Type {
    Strings,
    Objects,
    Object,
    Text,
    Boolean,
}

/// The keys each kind accepts, as OpenSearch's endpoints list them.
fn allowed(kind: Kind) -> &'static [(&'static str, Type)] {
    match kind {
        Kind::InternalUsers => &[
            ("backend_roles", Type::Strings),
            ("attributes", Type::Object),
            ("description", Type::Text),
            ("opendistro_security_roles", Type::Strings),
            ("hash", Type::Text),
            ("password", Type::Text),
        ],
        Kind::Roles => &[
            ("cluster_permissions", Type::Strings),
            ("tenant_permissions", Type::Objects),
            ("index_permissions", Type::Objects),
            ("description", Type::Text),
        ],
        Kind::RolesMapping => &[
            ("backend_roles", Type::Strings),
            ("and_backend_roles", Type::Strings),
            ("hosts", Type::Strings),
            ("users", Type::Strings),
            ("description", Type::Text),
        ],
        Kind::ActionGroups => &[
            ("allowed_actions", Type::Strings),
            ("description", Type::Text),
            ("type", Type::Text),
        ],
        Kind::Tenants => &[("description", Type::Text)],
    }
}

/// Checks `content` and returns the entry to store.
///
/// # Errors
///
/// The reply OpenSearch gives for the first problem.
pub fn entry(ctx: &Context<'_>, content: &Value) -> Result<Value, Reply> {
    let Value::Object(content) = content else {
        return Err(Reply::error("Could not parse content of request."));
    };
    check_keys(ctx, content)?;
    let mut content = content.clone();
    match ctx.kind {
        Kind::InternalUsers => user(ctx, &mut content)?,
        Kind::Roles => role(&content)?,
        Kind::RolesMapping => mapping(ctx)?,
        Kind::ActionGroups => action_group(ctx, &content)?,
        Kind::Tenants => {}
    }
    let entry = Value::Object(content);
    // The typed model is the last word on shapes the key check lets through (an attribute that is not a string, …).
    super::typed(ctx.kind, ctx.name, entry)
}

fn check_keys(ctx: &Context<'_>, content: &Map<String, Value>) -> Result<(), Reply> {
    let keys = allowed(ctx.kind);
    let admin_keys: &[(&str, Type)] = &[("hidden", Type::Boolean), ("reserved", Type::Boolean)];
    let find = |key: &str| {
        keys.iter()
            .chain(admin_keys.iter().filter(|_| ctx.admin))
            .find(|(name, _)| *name == key)
            .map(|(_, kind)| *kind)
    };
    let invalid: Vec<&str> = content
        .keys()
        .map(String::as_str)
        .filter(|key| find(key).is_none())
        .collect();
    if !invalid.is_empty() {
        return Err(Reply::invalid_keys(&invalid));
    }
    for (key, value) in content {
        let Some(expected) = find(key) else { continue };
        let wrong = match (expected, value) {
            (Type::Strings, Value::Array(items)) => {
                if items
                    .iter()
                    .any(|item| item.as_str().is_none_or(|s| s.trim().is_empty()))
                {
                    return Err(Reply::error(
                        "`null` or blank values are not allowed as json array elements",
                    ));
                }
                None
            }
            (Type::Objects, Value::Array(_))
            | (Type::Object, Value::Object(_))
            | (Type::Text, Value::String(_))
            | (Type::Boolean, Value::Bool(_)) => None,
            (Type::Strings | Type::Objects, _) => Some("Array expected"),
            (Type::Object, _) => Some("Object expected"),
            (Type::Text, _) => Some("String expected"),
            (Type::Boolean, _) => Some("Boolean expected"),
        };
        if let Some(message) = wrong {
            return Err(Reply::wrong_datatype(key, message));
        }
    }
    Ok(())
}

fn user(ctx: &Context<'_>, content: &mut Map<String, Value>) -> Result<(), Reply> {
    let name = ctx.name;
    if name.contains([':', '*', '?'])
        || (name.len() > 1 && name.starts_with('/') && name.ends_with('/'))
    {
        return Err(Reply::bad_request(
            "The account name must not contain ':', '*' or '?', and must not start and end with '/'.",
        ));
    }
    if service::is_service(&Value::Object(content.clone())) {
        service::lock(name, content, ctx.existing)?;
    }
    if let Some(Value::String(new)) = content.remove("password") {
        ctx.policy
            .check(name, &new)
            .map_err(|refusal| Reply::error(&refusal.to_string()))?;
        let hash = password::hash(&new).map_err(|err| Reply::internal(&err))?;
        content.insert("hash".to_owned(), Value::String(hash));
    }
    match content.get("hash").and_then(Value::as_str) {
        Some(hash) if !password::is_supported(hash) => {
            return Err(Reply::bad_request(
                "hash is not a bcrypt hash ($2a$, $2b$ or $2y$): Edgewit checks only bcrypt",
            ));
        }
        Some(_) => {}
        None => {
            let kept = ctx
                .existing
                .and_then(|existing| existing.get("hash"))
                .and_then(Value::as_str)
                .filter(|hash| !hash.is_empty())
                .ok_or_else(|| {
                    Reply::bad_request(
                        "Please specify either 'hash' or 'password' when creating a new internal user.",
                    )
                })?;
            content.insert("hash".to_owned(), Value::String(kept.to_owned()));
        }
    }
    let roles = content
        .get("opendistro_security_roles")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    for role in roles {
        role_is_usable(ctx, role)?;
    }
    Ok(())
}

fn role(content: &Map<String, Value>) -> Result<(), Reply> {
    let role: Role = serde_json::from_value(Value::Object(content.clone()))
        .map_err(|err| Reply::error(&format!("Invalid configuration: {err}")))?;
    validate::role(&role).map_err(|reason| Reply::error(&reason))?;
    if has_rest_admin(&role) {
        return Err(Reply::forbidden("Access denied"));
    }
    Ok(())
}

/// A role that grants `restapi:admin/…` can come only from `roles.yml`, as in OpenSearch.
#[must_use]
pub fn has_rest_admin(role: &Role) -> bool {
    role.cluster_permissions
        .iter()
        .any(|permission| permission.starts_with(REST_ADMIN))
}

fn mapping(ctx: &Context<'_>) -> Result<(), Reply> {
    role_is_usable(ctx, ctx.name)?;
    if ctx.config.roles.get(ctx.name).is_some_and(has_rest_admin) {
        return Err(Reply::forbidden("Access denied"));
    }
    Ok(())
}

fn action_group(ctx: &Context<'_>, content: &Map<String, Value>) -> Result<(), Reply> {
    let name = ctx.name;
    if ctx.config.roles.contains_key(name) {
        return Err(Reply::bad_request(&format!(
            "{name} is an existing role. A action group cannot be named with an existing role name."
        )));
    }
    if let Some(kind) = content.get("type").and_then(Value::as_str)
        && !["cluster", "index"].contains(&kind.to_lowercase().as_str())
    {
        return Err(Reply::bad_request(&format!(
            "Invalid action group type: {kind}. Supported types are: cluster, index."
        )));
    }
    let actions = content.get("allowed_actions").and_then(Value::as_array);
    if actions.is_some_and(|actions| actions.iter().any(|action| action.as_str() == Some(name))) {
        return Err(Reply::bad_request(&format!(
            "{name} cannot be an allowed_action of itself"
        )));
    }
    Ok(())
}

/// A role a user or mapping names must exist, and may be hidden only for an admin.
fn role_is_usable(ctx: &Context<'_>, role: &str) -> Result<(), Reply> {
    match ctx.config.roles.get(role) {
        None => Err(Reply::not_found(&format!("role '{role}' not found."))),
        Some(found) if found.hidden && !ctx.admin => Err(Reply::not_found(&format!(
            "Resource '{role}' is not available."
        ))),
        Some(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests;
