//! `/_plugins/_security/api/securityconfig` (`SecurityConfigApiAction`, ADRs 0364 and 0422): `GET` shows how users sign in,
//! `PUT` replaces it, and `PATCH` changes it with JSON Patch on `/config/dynamic/…`.

use serde_json::{Map, Value, json};

use super::{Reply, patch as json_patch};
use crate::authc::{Given, HeldBack, is_within};

/// The sections that a change is read from. The others say what Edgewit's own settings say.
const READ: [&str; 7] = [
    "http",
    "authc",
    "authz",
    "disable_rest_auth",
    "do_not_fail_on_forbidden",
    "do_not_fail_on_forbidden_empty",
    "on_behalf_of",
];

/// The configuration in force.
#[derive(Clone, Copy)]
pub struct Current<'a> {
    /// `config.dynamic` as `GET` shows it: every section, without secrets.
    pub shown: &'a Value,
    pub given: &'a Given,
}

/// A change: the new `config.dynamic`, and the reply for when it is in force.
pub type Changed = Result<(Map<String, Value>, Reply), Reply>;

/// `GET /api/securityconfig`: `{"config": {"dynamic": {…}}}`.
#[must_use]
pub fn get(shown: &Value) -> Reply {
    Reply {
        status: 200,
        body: json!({"config": {"dynamic": shown}}),
    }
}

/// `PUT /api/securityconfig/config`: the body is `{"dynamic": {…}}`, all of it.
///
/// # Errors
///
/// The plugin's 400s for an empty body, unknown keys and wrong types, and Edgewit's for a section that has no effect here
/// and for a hidden secret that is not there.
pub fn put(current: Current<'_>, body: &Value) -> Changed {
    let next = validate(current, body)?;
    Ok((next, Reply::message(200, "'config' updated.")))
}

/// `PATCH /api/securityconfig`: JSON Patch on what [`get`] shows.
///
/// # Errors
///
/// A body that is not a patch, a patch that does not apply or changes nothing, or a result [`put`] would refuse.
pub fn patch(current: Current<'_>, body: &Value) -> Changed {
    let operations = json_patch::parse(body).map_err(|message| Reply::bad_request(&message))?;
    let before = get(current.shown).body;
    let mut after = before.clone();
    json_patch::apply(&mut after, &operations).map_err(|message| Reply::bad_request(&message))?;
    if after == before {
        return Err(Reply::message(200, "No updates required"));
    }
    let content = super::fields(&after, &["config"])?;
    let next = validate(current, &content["config"])?;
    Ok((next, Reply::message(200, "Resource updated.")))
}

/// Checks `{"dynamic": {…}}`, and gives the sections to store with their secrets.
fn validate(current: Current<'_>, body: &Value) -> Result<Map<String, Value>, Reply> {
    let content = super::fields(body, &["dynamic"])?;
    let Some(Value::Object(dynamic)) = content.get("dynamic") else {
        return Err(Reply::wrong_datatype("dynamic", "Object expected"));
    };
    let mut next = Map::new();
    for (name, section) in dynamic {
        let shown = current.shown.get(name);
        if READ.contains(&name.as_str()) {
            next.insert(name.clone(), section.clone());
        } else if !shown.is_some_and(|shown| is_within(section, shown)) {
            return Err(Reply::error(&refusal(name)));
        }
    }
    let complete = current.given.complete(&mut next);
    complete.map_err(|HeldBack(path)| {
        Reply::error(&format!(
            "{path} is hidden, and there is no secret in that place to keep: send the secret itself"
        ))
    })?;
    Ok(next)
}

/// Why the section `name` cannot say something else than it does.
fn refusal(name: &str) -> String {
    let instead = match name {
        "kibana" => {
            "change it with PUT _plugins/_security/api/tenancy/config, or as security.dashboards.* in Edgewit's configuration"
        }
        "api_tokens" => "change it as security.api_tokens.* in Edgewit's configuration",
        _ => "Edgewit does not read it",
    };
    format!("{name} cannot be changed here: {instead}")
}

#[cfg(test)]
mod tests;
