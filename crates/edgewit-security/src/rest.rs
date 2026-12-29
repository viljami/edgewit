//! The security REST API's rules for internal users, roles, role mappings and action groups
//! (`/_plugins/_security/api/<kind>[/<name>]`), without HTTP: each operation takes the configuration in force and
//! returns OpenSearch's reply, and the new configuration when it changes. Messages and statuses are the plugin's.
//! <https://docs.opensearch.org/latest/security/access-control/api/>
//!
//! Reserved entries can be changed, and hidden ones seen, only by a caller with the endpoint's `restapi:admin/…`
//! permission. Built-in (static) entries can never be changed: they come with each version.

pub mod account;
pub mod allowlist;
pub mod audit;
pub mod content;
pub mod nodes_dn;
pub mod patch;
pub mod securityconfig;
pub mod service;
pub mod tenancy;

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::{
    model::{Kind, SecurityConfig},
    password::Policy,
};

/// The plugin's message for a change without a body.
pub const NO_BODY: &str = "Request body required for this action.";

/// The plugin's message for a list with an item that says nothing.
const BLANK_ITEM: &str = "`null` or blank values are not allowed as json array elements";

/// The plugin's message for a body it cannot read.
const NOT_PARSEABLE: &str = "Could not parse content of request.";

/// An answer: status and JSON body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
}

impl Reply {
    /// `{"status": "<NAME>", "message": …}`, the plugin's usual shape.
    #[must_use]
    pub fn message(status: u16, message: &str) -> Self {
        let name = match status {
            200 => "OK",
            201 => "CREATED",
            400 => "BAD_REQUEST",
            403 => "FORBIDDEN",
            404 => "NOT_FOUND",
            409 => "CONFLICT",
            501 => "NOT_IMPLEMENTED",
            _ => "INTERNAL_SERVER_ERROR",
        };
        Self {
            status,
            body: json!({"status": name, "message": message}),
        }
    }

    #[must_use]
    pub fn bad_request(message: &str) -> Self {
        Self::message(400, message)
    }

    #[must_use]
    pub fn forbidden(message: &str) -> Self {
        Self::message(403, message)
    }

    #[must_use]
    pub fn not_found(message: &str) -> Self {
        Self::message(404, message)
    }

    #[must_use]
    pub fn internal(message: &str) -> Self {
        Self::message(500, message)
    }

    /// A 400 from content validation: `{"status": "error", "reason": …}`.
    #[must_use]
    pub fn error(reason: &str) -> Self {
        Self {
            status: 400,
            body: json!({"status": "error", "reason": reason}),
        }
    }

    #[must_use]
    pub fn invalid_keys(keys: &[&str]) -> Self {
        Self {
            status: 400,
            body: json!({"status": "error", "reason": "Invalid configuration", "invalid_keys": {"keys": keys.join(",")}}),
        }
    }

    #[must_use]
    pub fn wrong_datatype(key: &str, expected: &str) -> Self {
        let mut body = json!({"status": "error", "reason": "Wrong datatype"});
        body[key] = expected.into();
        Self { status: 400, body }
    }
}

/// Who calls: whether it has the endpoint's `restapi:admin/…` permission.
#[derive(Debug, Clone, Copy)]
pub struct Caller {
    pub admin: bool,
}

/// A change: the new configuration and the reply.
pub type Changed = Result<(SecurityConfig, Reply), Reply>;

/// `GET /api/<kind>[/<name>]`: every entry, or one. Hidden entries are left out for a caller that is not admin, and a
/// user's hash is always shown as `""`.
#[must_use]
pub fn get(config: &SecurityConfig, kind: Kind, name: Option<&str>, caller: Caller) -> Reply {
    let entries = entries(config, kind);
    let shown = |entry: &Value| caller.admin || !flag(entry, "hidden");
    let body: Map<String, Value> = match name {
        Some(name) => match entries.get(name) {
            Some(entry) if shown(entry) => [(name.to_owned(), redact(kind, entry))]
                .into_iter()
                .collect(),
            Some(_) => return Reply::not_found(&format!("Resource '{name}' is not available.")),
            None => {
                return Reply::not_found(&format!("{} '{name}' not found.", kind.resource_name()));
            }
        },
        None => entries
            .iter()
            .filter(|(_, entry)| shown(entry))
            .map(|(name, entry)| (name.clone(), redact(kind, entry)))
            .collect(),
    };
    Reply {
        status: 200,
        body: Value::Object(body),
    }
}

/// `PUT /api/<kind>/<name>`: creates or replaces one entry.
///
/// # Errors
///
/// The reply for a missing name, an entry the caller may not change, or content that does not validate.
pub fn put(
    config: &SecurityConfig,
    kind: Kind,
    name: Option<&str>,
    body: &Value,
    caller: Caller,
    policy: Policy,
) -> Changed {
    let name = required_name(kind, name)?;
    let mut entries = entries(config, kind);
    let existing = entries.get(name).cloned();
    if let Some(existing) = &existing {
        mutable(name, existing, caller)?;
    }
    let context = content::Context {
        kind,
        name,
        admin: caller.admin,
        config,
        existing: existing.as_ref(),
        policy,
    };
    let entry = content::entry(&context, body)?;
    entries.insert(name.to_owned(), entry);
    let reply = if existing.is_some() {
        Reply::message(200, &format!("'{name}' updated."))
    } else {
        Reply::message(201, &format!("'{name}' created."))
    };
    Ok((with_entries(config, kind, entries)?, reply))
}

/// `DELETE /api/<kind>/<name>`.
///
/// # Errors
///
/// The reply for a missing name or entry, or one the caller may not change.
pub fn delete(config: &SecurityConfig, kind: Kind, name: Option<&str>, caller: Caller) -> Changed {
    let name = required_name(kind, name)?;
    let mut entries = entries(config, kind);
    let Some(existing) = entries.get(name) else {
        return Err(Reply::not_found(&format!(
            "{} '{name}' not found.",
            kind.resource_name()
        )));
    };
    mutable(name, existing, caller)?;
    entries.remove(name);
    let reply = Reply::message(200, &format!("'{name}' deleted."));
    Ok((with_entries(config, kind, entries)?, reply))
}

/// `PATCH /api/<kind>[/<name>]`: JSON Patch on one entry, or on the whole kind (paths then start with the entry's
/// name). Every entry the patch changes is checked as a PUT of it would be.
///
/// # Errors
///
/// The reply for a malformed patch, an entry the caller may not change, or a result that does not validate.
pub fn patch(
    config: &SecurityConfig,
    kind: Kind,
    name: Option<&str>,
    body: &Value,
    caller: Caller,
    policy: Policy,
) -> Changed {
    let operations = patch::parse(body).map_err(|message| Reply::bad_request(&message))?;
    let before = entries(config, kind);
    let mut after = Value::Object(before.clone());
    let changed: BTreeSet<String> = if let Some(name) = name {
        let existing = before.get(name).ok_or_else(|| {
            Reply::not_found(&format!("{} '{name}' not found.", kind.resource_name()))
        })?;
        mutable(name, existing, caller)?;
        let mut entry = editable(existing);
        patch::apply(&mut entry, &operations).map_err(|message| Reply::bad_request(&message))?;
        after[name] = entry;
        [name.to_owned()].into()
    } else {
        for entry in after
            .as_object_mut()
            .into_iter()
            .flat_map(|map| map.values_mut())
        {
            *entry = editable(entry);
        }
        patch::apply(&mut after, &operations).map_err(|message| Reply::bad_request(&message))?;
        operations
            .iter()
            .filter_map(|op| op.path.first().cloned())
            .collect()
    };
    let Value::Object(mut after) = after else {
        return Err(Reply::bad_request("Wrong request body"));
    };
    let mut any = false;
    for entry_name in &changed {
        let old = before.get(entry_name);
        let new = after.get(entry_name).cloned();
        if old.is_some_and(|old| Some(&editable(old)) == new.as_ref()) {
            after.insert(entry_name.clone(), old.cloned().unwrap_or_default());
            continue;
        }
        any = true;
        if let Some(old) = old {
            mutable(entry_name, old, caller)?;
        }
        if let Some(new) = new {
            let context = content::Context {
                kind,
                name: entry_name,
                admin: caller.admin,
                config,
                existing: old,
                policy,
            };
            after.insert(entry_name.clone(), content::entry(&context, &new)?);
        }
    }
    // Entries the patch did not touch keep their stored form, flags included.
    for (entry_name, old) in &before {
        if !changed.contains(entry_name) {
            after.insert(entry_name.clone(), old.clone());
        }
    }
    if !any {
        return Err(Reply::message(200, "No updates required"));
    }
    let reply = Reply::message(
        200,
        &name.map_or_else(
            || "Resource updated.".to_owned(),
            |name| format!("'{name}' updated."),
        ),
    );
    Ok((with_entries(config, kind, after)?, reply))
}

fn required_name(kind: Kind, name: Option<&str>) -> Result<&str, Reply> {
    name.filter(|name| !name.is_empty())
        .ok_or_else(|| Reply::bad_request(&format!("No {} specified.", kind.resource_name())))
}

/// Whether `caller` may change the existing entry `name`: never a static one; a hidden or reserved one only as admin.
fn mutable(name: &str, entry: &Value, caller: Caller) -> Result<(), Reply> {
    if flag(entry, "static") {
        return Err(Reply::forbidden(&format!("Resource '{name}' is static.")));
    }
    if caller.admin {
        return Ok(());
    }
    if flag(entry, "hidden") {
        return Err(Reply::not_found(&format!(
            "Resource '{name}' is not available."
        )));
    }
    if flag(entry, "reserved") {
        return Err(Reply::forbidden(&format!("Resource '{name}' is reserved.")));
    }
    Ok(())
}

/// The fields of `body`, all of which must be `known`, as the plugin's `RequestContentValidator` checks them first.
fn fields<'a>(body: &'a Value, known: &[&str]) -> Result<&'a Map<String, Value>, Reply> {
    let content = match body {
        Value::Object(content) if !content.is_empty() => content,
        Value::Object(_) => return Err(Reply::error(NO_BODY)),
        Value::Array(items) if items.is_empty() => return Err(Reply::error(NO_BODY)),
        _ => return Err(Reply::error(NOT_PARSEABLE)),
    };
    let names = content.keys().map(String::as_str);
    let unknown: Vec<&str> = names.filter(|name| !known.contains(name)).collect();
    if unknown.is_empty() {
        Ok(content)
    } else {
        Err(Reply::invalid_keys(&unknown))
    }
}

/// What the plugin reads as a boolean: one, or its name as a text.
fn boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(value) => Some(*value),
        Value::String(text) => text.to_ascii_lowercase().parse().ok(),
        _ => None,
    }
}

/// Whether `item` of a list says nothing.
fn is_blank(item: &Value) -> bool {
    item.is_null() || item.as_str().is_some_and(|text| text.trim().is_empty())
}

fn flag(entry: &Value, key: &str) -> bool {
    entry.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// An entry as a patch edits it: without `static`, and without `hidden` and `reserved` when they are false, so a
/// patched entry checks like a PUT body.
fn editable(entry: &Value) -> Value {
    let mut entry = entry.clone();
    if let Value::Object(map) = &mut entry {
        map.remove("static");
        for key in ["hidden", "reserved"] {
            if map.get(key) == Some(&Value::Bool(false)) {
                map.remove(key);
            }
        }
    }
    entry
}

/// An entry as GET shows it: a user's hash is `""`.
fn redact(kind: Kind, entry: &Value) -> Value {
    let mut entry = entry.clone();
    if kind == Kind::InternalUsers {
        entry["hash"] = Value::String(String::new());
    }
    entry
}

/// The entries of `kind` as JSON objects, in their stored form.
#[must_use]
pub fn entries(config: &SecurityConfig, kind: Kind) -> Map<String, Value> {
    let value = match kind {
        Kind::InternalUsers => serde_json::to_value(&config.internal_users),
        Kind::Roles => serde_json::to_value(&config.roles),
        Kind::RolesMapping => serde_json::to_value(&config.roles_mapping),
        Kind::ActionGroups => serde_json::to_value(&config.action_groups),
        Kind::Tenants => serde_json::to_value(&config.tenants),
    };
    match value {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// `config` with the entries of `kind` replaced.
fn with_entries(
    config: &SecurityConfig,
    kind: Kind,
    entries: Map<String, Value>,
) -> Result<SecurityConfig, Reply> {
    let mut config = config.clone();
    let value = Value::Object(entries);
    let invalid = |err: serde_json::Error| Reply::error(&format!("Invalid configuration: {err}"));
    match kind {
        Kind::InternalUsers => {
            config.internal_users = serde_json::from_value(value).map_err(invalid)?;
        }
        Kind::Roles => config.roles = serde_json::from_value(value).map_err(invalid)?,
        Kind::RolesMapping => {
            config.roles_mapping = serde_json::from_value(value).map_err(invalid)?;
        }
        Kind::ActionGroups => {
            config.action_groups = serde_json::from_value(value).map_err(invalid)?;
        }
        Kind::Tenants => config.tenants = serde_json::from_value(value).map_err(invalid)?,
    }
    Ok(config)
}

/// `entry` through the typed model of `kind`: its stored form, every field present.
///
/// # Errors
///
/// A 400 naming the entry when it does not fit the model.
pub fn typed(kind: Kind, name: &str, entry: Value) -> Result<Value, Reply> {
    let invalid = |err: serde_json::Error| {
        Reply::error(&format!(
            "Invalid configuration for {} '{name}': {err}",
            kind.resource_name()
        ))
    };
    let typed = match kind {
        Kind::InternalUsers => serde_json::from_value::<crate::model::InternalUser>(entry)
            .and_then(serde_json::to_value),
        Kind::Roles => {
            serde_json::from_value::<crate::model::Role>(entry).and_then(serde_json::to_value)
        }
        Kind::RolesMapping => serde_json::from_value::<crate::model::RoleMapping>(entry)
            .and_then(serde_json::to_value),
        Kind::ActionGroups => serde_json::from_value::<crate::model::ActionGroup>(entry)
            .and_then(serde_json::to_value),
        Kind::Tenants => {
            serde_json::from_value::<crate::model::Tenant>(entry).and_then(serde_json::to_value)
        }
    };
    typed.map_err(invalid)
}

#[cfg(test)]
mod tests;
