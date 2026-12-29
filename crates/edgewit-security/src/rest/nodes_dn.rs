//! `/_plugins/_security/api/nodesdn[/{name}]` (`NodesDnApiAction`, ADR 0474): `GET` shows the entries, `PUT` and `DELETE`
//! change one, and `PATCH` one or several with JSON Patch. Messages and statuses are the plugin's.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{Reply, patch as json_patch};
use crate::nodes_dn::{Entry, NodesDn};

/// The entry of `security.nodes_dn`, which is only shown.
pub const FIXED: &str = "STATIC_OPENSEARCH_YML_NODES_DN";

/// The only field of an entry.
const FIELD: &str = "nodes_dn";

/// A change: the new entries and the reply.
pub type Changed = Result<(NodesDn, Reply), Reply>;

/// `GET`: every entry, or the one with the `name`, and with them the names `fixed` in the configuration.
#[must_use]
pub fn get(current: &NodesDn, name: Option<&str>, fixed: Option<&[String]>) -> Reply {
    let mut body = match name {
        None => json!(current),
        Some(name) => match current.get(name) {
            Some(entry) => json!({name: entry}),
            None => return not_found(name),
        },
    };
    if let Some(fixed) = fixed {
        body[FIXED] = json!({FIELD: fixed});
    }
    Reply { status: 200, body }
}

/// `PUT /{name}`: creates or replaces an entry.
///
/// # Errors
///
/// The plugin's 403 for the names of the configuration, and its 400s for a body.
pub fn put(current: &NodesDn, name: &str, body: &Value) -> Changed {
    let entry = validate(body)?;
    changeable(name)?;
    let mut next = current.clone();
    let reply = match next.insert(name.to_owned(), entry) {
        Some(_) => Reply::message(200, &format!("'{name}' updated.")),
        None => Reply::message(201, &format!("'{name}' created.")),
    };
    Ok((next, reply))
}

/// `DELETE /{name}`.
///
/// # Errors
///
/// The plugin's 403 for the names of the configuration, and its 404.
pub fn delete(current: &NodesDn, name: &str) -> Changed {
    changeable(name)?;
    let mut next = current.clone();
    match next.remove(name) {
        Some(_) => Ok((next, Reply::message(200, &format!("'{name}' deleted.")))),
        None => Err(not_found(name)),
    }
}

/// `PATCH` of the entry `name`, or of all of them, whose paths then start with the name of an entry.
///
/// # Errors
///
/// A body that is not a patch, a patch that does not apply or changes nothing, or a result [`put`] would refuse.
pub fn patch(current: &NodesDn, name: Option<&str>, body: &Value) -> Changed {
    let operations = json_patch::parse(body).map_err(|message| Reply::bad_request(&message))?;
    let before = json!(current);
    let mut after = before.clone();
    let part = match name {
        None => &mut after,
        Some(name) if current.contains_key(name) => &mut after[name],
        Some(name) => return Err(not_found(name)),
    };
    json_patch::apply(part, &operations).map_err(|message| Reply::bad_request(&message))?;
    if after == before {
        return Err(Reply::message(200, "No updates required"));
    }
    let Value::Object(after) = after else {
        return Err(Reply::bad_request("Wrong request body"));
    };
    let names: BTreeSet<&String> = after.keys().chain(current.keys()).collect();
    let mut next = NodesDn::new();
    for name in names {
        match (after.get(name), current.get(name)) {
            (Some(new), Some(old)) if *new == json!(old) => {
                next.insert(name.clone(), old.clone());
            }
            (new, _) => {
                changeable(name)?;
                if let Some(new) = new {
                    next.insert(name.clone(), validate(new)?);
                }
            }
        }
    }
    let said = name.map_or_else(
        || "Resource updated.".to_owned(),
        |name| format!("'{name}' updated."),
    );
    Ok((next, Reply::message(200, &said)))
}

fn not_found(name: &str) -> Reply {
    Reply::not_found(&format!("nodesdn '{name}' not found."))
}

fn changeable(name: &str) -> Result<(), Reply> {
    if name == FIXED {
        return Err(Reply::forbidden(&format!(
            "Resource '{FIXED}' is read-only."
        )));
    }
    Ok(())
}

/// Checks an entry as the plugin's `RequestContentValidator` does and reads it.
fn validate(body: &Value) -> Result<Entry, Reply> {
    let content = match super::fields(body, &[FIELD]) {
        Ok(content) => content,
        Err(mut refused) if refused.body.get("invalid_keys").is_some() => {
            if body.get(FIELD).is_none() {
                refused.body["missing_mandatory_keys"] = json!({"keys": FIELD});
            }
            return Err(refused);
        }
        Err(refused) => return Err(refused),
    };
    let Some(Value::Array(names)) = content.get(FIELD) else {
        return Err(Reply::wrong_datatype(FIELD, "Array expected"));
    };
    if names.iter().any(super::is_blank) {
        return Err(Reply::error(super::BLANK_ITEM));
    }
    // Numbers and booleans count as their texts.
    let text = |name: &Value| match name {
        Value::String(name) => Some(name.clone()),
        Value::Number(_) | Value::Bool(_) => Some(name.to_string()),
        _ => None,
    };
    let nodes_dn: Option<Vec<String>> = names.iter().map(text).collect();
    let nodes_dn = nodes_dn.ok_or_else(|| Reply::error(super::NOT_PARSEABLE))?;
    Ok(Entry { nodes_dn })
}

#[cfg(test)]
mod tests;
