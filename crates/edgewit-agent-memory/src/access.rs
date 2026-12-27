//! Who may use a container, and whose memories they see there.

use serde_json::{Value, json};

use crate::OWNER;

/// Somebody who is signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub backend_roles: Vec<String>,
    pub roles: Vec<String>,
}

impl User {
    #[must_use]
    pub fn is_admin(&self) -> bool {
        self.roles.iter().any(|role| role == "all_access")
    }

    /// The user as a container has its owner.
    pub(crate) fn show(&self) -> Value {
        json!({
            "name": self.name, "backend_roles": self.backend_roles, "roles": self.roles,
            "custom_attribute_names": [],
        })
    }

    fn has_one_of(&self, roles: &Value) -> bool {
        let mut roles = roles.as_array().into_iter().flatten();
        roles.any(|role| {
            let mut own = self.backend_roles.iter();
            own.any(|own| role.as_str() == Some(own))
        })
    }
}

/// Whether `user` may use `container`: its owner, somebody with one of its backend roles, or, when it names none, with
/// one of the owner's. With security off there is no user, and everybody may.
#[must_use]
pub fn may_use(user: Option<&User>, container: &Value) -> bool {
    let Some(user) = user else { return true };
    let owner = &container["owner"];
    if user.is_admin() || owner["name"].as_str() == Some(&user.name) {
        return true;
    }
    let roles = &container["backend_roles"];
    let is_shared = roles.as_array().is_some_and(|roles| !roles.is_empty());
    user.has_one_of(if is_shared {
        roles
    } else {
        &owner["backend_roles"]
    })
}

/// Whether what `owner` wrote is `user`'s.
#[must_use]
pub fn owns(user: Option<&User>, owner: &Value) -> bool {
    user.is_none_or(|user| user.is_admin() || owner.as_str() == Some(&user.name))
}

/// The query for what `user` wrote; `None` for all of it.
#[must_use]
pub fn own(user: Option<&User>) -> Option<Value> {
    let user = user.filter(|user| !user.is_admin())?;
    Some(json!({"term": {OWNER: user.name}}))
}

/// The query for the containers that `user` may use; `None` for all of them.
#[must_use]
pub fn usable(user: Option<&User>) -> Option<Value> {
    let user = user.filter(|user| !user.is_admin())?;
    let roles = &user.backend_roles;
    let owner = |query: Value| json!({"nested": {"path": "owner", "query": query}});
    Some(json!({"bool": {"should": [
        {"terms": {"backend_roles.keyword": roles}},
        owner(json!({"term": {"owner.name.keyword": user.name}})),
        {"bool": {
            "filter": [owner(json!({"terms": {"owner.backend_roles.keyword": roles}}))],
            "must_not": [{"exists": {"field": "backend_roles"}}],
        }},
    ]}}))
}

#[cfg(test)]
mod tests;
