//! Index policies, rollups, transforms and snapshot policies that belong to a team (ADR 0452): with
//! `plugins.index_management.filter_by_backend_roles`, or the setting of snapshot policies, a user sees and changes only
//! those of users who share a backend role with them.

use std::convert::Infallible;

use axum::{extract::FromRequestParts, http::request::Parts};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    ism::Policy,
};
use serde_json::Value;

use crate::{
    security::{Caller, teams::Team},
    state::AppState,
};

/// Whether teams are kept apart: for index policies, rollups and transforms.
pub const FILTER: &str = "plugins.index_management.filter_by_backend_roles";
/// The same for snapshot policies.
pub const SNAPSHOT_FILTER: &str = "plugins.snapshot_management.filter_by_backend_roles";

/// Who asks for index policies, rollups or transforms.
#[derive(Debug, Clone, Default)]
pub struct Keeper(Team);

/// Who asks for snapshot policies.
#[derive(Debug)]
pub struct SnapshotKeeper(pub Keeper);

impl FromRequestParts<AppState> for Keeper {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Infallible> {
        Ok(Self::of(parts, state, FILTER))
    }
}

impl FromRequestParts<AppState> for SnapshotKeeper {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Infallible> {
        Ok(Self(Keeper::of(parts, state, SNAPSHOT_FILTER)))
    }
}

fn forbidden(reason: impl Into<String>) -> IndexError {
    IndexError::of(ErrorKind::IndexManagementForbidden, reason)
}

impl Keeper {
    fn of(parts: &Parts, state: &AppState, filter: &str) -> Self {
        let caller = parts.extensions.get::<Caller>();
        Self(Team::of(&state.node.settings, caller, filter, None))
    }

    /// The backend roles that something of this user belongs to. None when security is off.
    #[must_use]
    pub fn owners(&self) -> Option<Vec<String>> {
        self.0.backend_roles()
    }

    /// Refuses a user who has no team to make something for.
    ///
    /// # Errors
    ///
    /// 403 `index_management_exception`.
    pub fn check(&self) -> Result<(), IndexError> {
        if self.0.is_apart && self.0.member.is_none() {
            return Err(forbidden(
                "Filter by user backend roles in IndexManagement is not supported with security disabled",
            ));
        }
        if self.0.is_missing() {
            return Err(forbidden(
                "User doesn't have backend roles configured. Contact administrator",
            ));
        }
        Ok(())
    }

    /// Whether the user may use what belongs to the backend roles `owners`. Without any, it was made while security was
    /// off, and is everybody's.
    #[must_use]
    pub fn may_use(&self, owners: Option<&[String]>) -> bool {
        owners.is_none_or(|owners| self.0.may_use(owners))
    }

    /// Refuses the use of the `what` with this `id`, which belongs to `owners`, by another team.
    ///
    /// # Errors
    ///
    /// 403 `index_management_exception`.
    pub fn check_use(
        &self,
        what: &str,
        id: &str,
        owners: Option<&[String]>,
    ) -> Result<(), IndexError> {
        if self.may_use(owners) {
            return Ok(());
        }
        Err(forbidden(format!(
            "Do not have permission for {what} [{id}]"
        )))
    }

    /// [`Keeper::check_use`] of the index policy `id`. One that is not there is for the caller to refuse.
    ///
    /// # Errors
    ///
    /// 403 `index_management_exception`; `i_o_exception`.
    pub fn check_policy(&self, engine: &Engine, id: &str) -> Result<(), IndexError> {
        let Some((policy, _)) = engine.ism().policy(id)? else {
            return Ok(());
        };
        self.check_use("policy", id, owners(&policy).as_deref())
    }
}

/// The backend roles of the user who wrote `policy`.
#[must_use]
pub fn owners(policy: &Policy) -> Option<Vec<String>> {
    let roles = policy.user.as_ref()?["backend_roles"].as_array();
    let roles = roles.into_iter().flatten().filter_map(Value::as_str);
    Some(roles.map(str::to_owned).collect())
}
