//! Service accounts: internal users with the attribute `service: "true"`, which have no password that a person knows. A
//! caller with REST API access asks for one (`POST /api/internalusers/<name>/authtoken`), and the one before it ends.

use serde_json::{Map, Value};

use super::{Caller, Changed, Reply, entries, mutable, with_entries};
use crate::{
    model::{Kind, SecurityConfig},
    password,
};

/// Whether the attribute `name` of the user `entry` says yes.
fn says(entry: &Value, name: &str) -> bool {
    let value = entry["attributes"][name].as_str();
    value.is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

/// Whether the user `entry` is a service account.
#[must_use]
pub fn is_service(entry: &Value) -> bool {
    says(entry, "service")
}

/// Leaves only those `users` that the parameter `filterBy` asks for: `service` accounts, or the others (`internal`). As in
/// OpenSearch, any other value asks for all.
pub fn filter(users: &mut Value, filter_by: &str) {
    let wanted = match filter_by.to_ascii_lowercase().as_str() {
        "service" => true,
        "internal" => false,
        _ => return,
    };
    if let Value::Object(users) = users {
        users.retain(|_, user| is_service(user) == wanted);
    }
}

/// Gives the new or changed service account `name` in `content` a password that nobody knows.
///
/// # Errors
///
/// The reply to content that has one, or another hash than the account `existing` had.
pub(super) fn lock(
    name: &str,
    content: &mut Map<String, Value>,
    existing: Option<&Value>,
) -> Result<(), Reply> {
    let given = |key: &str| content.get(key).filter(|value| **value != "");
    if given("password").is_some() {
        return Err(Reply::bad_request(&format!(
            "A password cannot be provided for a service account. Failed to register service account: {name}"
        )));
    }
    match given("hash") {
        // A patch of something else.
        Some(hash) if existing.is_some_and(|existing| existing["hash"] == *hash) => {}
        Some(_) => {
            return Err(Reply::bad_request(&format!(
                "A password hash cannot be provided for service account. Failed to register service account: {name}"
            )));
        }
        None => {
            content.insert("hash".to_owned(), hashed(&password::random())?.into());
        }
    }
    content.remove("password");
    Ok(())
}

fn hashed(password: &str) -> Result<String, Reply> {
    password::hash(password).map_err(|err| Reply::internal(&err))
}

/// `POST /api/internalusers/<name>/authtoken`: a new password for the service account `name`. Runs bcrypt: call it off the
/// async runtime.
///
/// # Errors
///
/// The reply for a user that is not there, that `caller` may not change, or that is no enabled service account.
pub fn token(config: &SecurityConfig, name: &str, caller: Caller) -> Changed {
    let mut users = entries(config, Kind::InternalUsers);
    let user = users
        .get_mut(name)
        .ok_or_else(|| Reply::not_found(&format!("user '{name}' not found.")))?;
    mutable(name, user, caller)?;
    if !is_service(user) || !says(user, "enabled") {
        return Err(Reply::bad_request(
            "An auth token could not be generated for the specified account.",
        ));
    }
    let password = password::random();
    user["hash"] = hashed(&password)?.into();
    let reply = Reply::message(
        200,
        &format!(
            "'{name}' authtoken generated Basic auth token with user={name}, password={password}"
        ),
    );
    Ok((with_entries(config, Kind::InternalUsers, users)?, reply))
}

#[cfg(test)]
mod tests;
