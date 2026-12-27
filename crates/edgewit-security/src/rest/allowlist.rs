//! `/_plugins/_security/api/allowlist` (`AllowlistApiAction`, ADR 0420): `GET` shows the allowlist, `PUT` replaces it, and
//! `PATCH` changes it with JSON Patch on `/config/…`. What a `PUT` leaves out is off or empty.

use serde_json::{Value, json};

use super::{Reply, patch as json_patch};
use crate::allowlist::{Allowlist, from_value};

/// A change: the new allowlist and the reply.
pub type Changed = Result<(Allowlist, Reply), Reply>;

/// The plugin's message for a body it cannot read.
const NOT_PARSEABLE: &str = "Could not parse content of request.";

/// `GET /api/allowlist`: `{"config": {…}}`.
#[must_use]
pub fn get(current: &Allowlist) -> Reply {
    Reply {
        status: 200,
        body: json!({"config": current}),
    }
}

/// `PUT /api/allowlist`: the body is the whole allowlist.
///
/// # Errors
///
/// The plugin's 400s for an empty body, unknown keys and wrong types.
pub fn put(_: &Allowlist, body: &Value) -> Changed {
    let list = validate(body)?;
    Ok((list, Reply::message(200, "'config' updated.")))
}

/// `PATCH /api/allowlist`: JSON Patch on `{"config": {…}}`.
///
/// # Errors
///
/// A body that is not a patch, a patch that does not apply or changes nothing, or a result [`put`] would refuse.
pub fn patch(current: &Allowlist, body: &Value) -> Changed {
    let operations = json_patch::parse(body).map_err(|message| Reply::bad_request(&message))?;
    let before = json!({"config": current});
    let mut after = before.clone();
    json_patch::apply(&mut after, &operations).map_err(|message| Reply::bad_request(&message))?;
    if after == before {
        return Err(Reply::message(200, "No updates required"));
    }
    let Some(config) = after.get("config") else {
        return Err(Reply::bad_request("Wrong request body"));
    };
    if let Some(other) = after
        .as_object()
        .and_then(|all| all.keys().find(|key| *key != "config"))
    {
        return Err(Reply::invalid_keys(&[other]));
    }
    let list = validate(config)?;
    Ok((list, Reply::message(200, "Resource updated.")))
}

/// Checks a body as the plugin's `RequestContentValidator` does and reads it.
fn validate(body: &Value) -> Result<Allowlist, Reply> {
    let Value::Object(content) = body else {
        return Err(Reply::error(NOT_PARSEABLE));
    };
    if content.is_empty() {
        return Err(Reply::error(super::NO_BODY));
    }
    let known = ["enabled", "requests"];
    let unknown: Vec<&str> = content.keys().map(String::as_str).collect();
    let unknown: Vec<&str> = unknown
        .into_iter()
        .filter(|key| !known.contains(key))
        .collect();
    if !unknown.is_empty() {
        return Err(Reply::invalid_keys(&unknown));
    }
    let mut content = content.clone();
    if let Some(enabled) = content.get_mut("enabled") {
        let Some(read) = super::boolean(enabled) else {
            return Err(Reply::wrong_datatype("enabled", "Boolean expected"));
        };
        *enabled = read.into();
    }
    if let Some(requests) = content.get("requests") {
        let Value::Object(requests) = requests else {
            return Err(Reply::wrong_datatype("requests", "Object expected"));
        };
        let mut methods = requests.values().filter_map(Value::as_array).flatten();
        if methods.any(super::is_blank) {
            return Err(Reply::error(super::BLANK_ITEM));
        }
    }
    from_value(Value::Object(content)).map_err(|_| Reply::error(NOT_PARSEABLE))
}

#[cfg(test)]
mod tests;
