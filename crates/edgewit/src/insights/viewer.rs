//! Whose searches a user sees, as `search.insights.top_queries.filter_by_mode` says.

use serde_json::{Value, json};

use super::{record::Who, settings};
use crate::{cluster_settings::Store, security::Caller};

/// The role whose users see everything.
const ADMIN: &str = "all_access";

/// What the searches that a request may show have in common.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Viewer {
    /// Sees all.
    Everything,
    /// Sees those of the user with this name.
    Name(String),
    /// Sees those of users with one of these backend roles.
    BackendRoles(Vec<String>),
}

impl Viewer {
    /// What `caller` sees. Without sign-in nobody has a name, so with a filter nobody sees anything.
    pub(super) fn new(settings: &Store, caller: Option<&Caller>) -> Self {
        let mode = settings.value(settings::FILTER).to_lowercase();
        if mode == "none" || caller.is_some_and(|caller| caller.0.roles().contains(ADMIN)) {
            return Self::Everything;
        }
        let user = caller.map(|caller| &caller.0.user);
        match user {
            Some(user) if mode == "username" => Self::Name(user.name.clone()),
            Some(user) => Self::BackendRoles(user.backend_roles.clone()),
            None => Self::BackendRoles(Vec::new()),
        }
    }

    /// Whether there is any search that it could see.
    pub(super) fn sees_any(&self) -> bool {
        !matches!(self, Self::BackendRoles(roles) if roles.is_empty())
    }

    /// The query for what it sees; none if it sees all.
    pub(super) fn query(&self) -> Option<Value> {
        match self {
            Self::Everything => None,
            Self::Name(name) => Some(json!({"term": {"username": name}})),
            Self::BackendRoles(roles) => Some(json!({"terms": {"backend_roles": roles}})),
        }
    }

    /// Whether it sees a search of `who`.
    pub(super) fn sees(&self, who: Option<&Who>) -> bool {
        let user = who.and_then(|who| who.user.as_ref());
        match (self, user) {
            (Self::Everything, _) => true,
            (_, None) => false,
            (Self::Name(name), Some((of, ..))) => name == of,
            (Self::BackendRoles(roles), Some((.., of))) => {
                roles.iter().any(|role| of.contains(role))
            }
        }
    }
}

#[cfg(test)]
mod tests;
