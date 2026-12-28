//! Monitors and workflows that belong to a team (ADR 0451): with `plugins.alerting.filter_by_backend_roles`, a user sees
//! and changes only those that share backend roles with them, and only the alerts, findings and comments of these.

use std::collections::BTreeMap;

use axum::Extension;
use edgewit_alerting::Refusal;
use edgewit_security::teams::Unfit;
use serde_json::{Value, json};

use super::{
    parse,
    store::{Monitors, Stored},
};
use crate::{
    error::OpenSearchError,
    security::{Caller, teams},
    state::AppState,
};

/// Whether a user needs to share backend roles.
pub const FILTER: &str = "plugins.alerting.filter_by_backend_roles";
/// Which of them.
pub const STRATEGY: &str = "plugins.alerting.filter_by_backend_roles_access_strategy";

/// Who asks, and what the settings let them use.
#[derive(Debug, Clone)]
pub(super) struct Team(teams::Team);

impl Team {
    pub fn of(state: &AppState, caller: Option<&Extension<Caller>>) -> Self {
        let caller = caller.map(|caller| &caller.0);
        Self(teams::Team::of(
            &state.node.settings,
            caller,
            FILTER,
            Some(STRATEGY),
        ))
    }

    /// Refuses a user who can share nothing.
    pub fn check(&self) -> Result<(), Refusal> {
        if self.0.is_apart && self.0.member.is_none() {
            let reason = "Filter by user backend roles is enabled with security disabled.";
            return Err(Refusal::status(403, reason));
        }
        if self.is_narrow() && self.0.is_missing() {
            let reason = "User doesn't have backend roles configured. Contact administrator";
            return Err(Refusal::status(403, reason));
        }
        Ok(())
    }

    /// Whether this user may use `stored`.
    pub fn may_use(&self, stored: &Stored) -> bool {
        if !self.0.is_apart {
            return true;
        }
        let owners = stored.owners();
        self.0.member.is_some() && owners.map_or(!self.is_narrow(), |owners| self.0.may_use(owners))
    }

    /// Refuses the use of `stored`, which is the monitor or workflow `id`, by another team.
    pub fn check_use(&self, what: &str, id: &str, stored: Option<&Stored>) -> Result<(), Refusal> {
        if stored.map_or(!self.is_narrow(), |stored| self.may_use(stored)) {
            return Ok(());
        }
        Err(Refusal::status(
            403,
            format!("Do not have permissions to resource, {what}, with id, {id}"),
        ))
    }

    /// Whether lists leave something out for this user.
    pub fn is_narrow(&self) -> bool {
        self.0.outsider().is_some()
    }

    /// Whether lists show `stored` to this user: one shared backend role is enough there.
    pub fn sees(&self, stored: &Stored) -> bool {
        self.0.sees(stored.owners().unwrap_or_default())
    }

    /// The search for the alerts and findings that this user may see. None when that is all of them.
    pub fn filter(&self, stored: &Monitors) -> Option<Value> {
        let seen = |all: &BTreeMap<String, Stored>| -> Vec<String> {
            let seen = all.iter().filter(|(_, stored)| self.sees(stored));
            seen.map(|(id, _)| id.clone()).collect()
        };
        self.is_narrow().then(|| {
            // The alert of a workflow itself has no monitor.
            let of_workflows = [
                json!({"term": {"monitor_id": ""}}),
                json!({"terms": {"workflow_id": seen(&stored.workflows)}}),
            ];
            json!({"bool": {"should": [
                {"terms": {"monitor_id": seen(&stored.monitors)}},
                {"bool": {"filter": of_workflows}},
            ]}})
        })
    }

    /// Lets the search `body`, a `bool` with filters, find only what [`Team::filter`] says.
    pub fn narrow(&self, stored: &Monitors, body: &mut Value) {
        let filters = body.pointer_mut("/query/bool/filter");
        if let Some(filters) = filters.and_then(Value::as_array_mut) {
            filters.extend(self.filter(stored));
        }
    }

    /// The backend roles that a monitor or workflow has once this user wrote it, who `asked` for some, over `before`.
    /// None when these are the user's own.
    pub fn owners(
        &self,
        asked: Option<Vec<String>>,
        before: Option<&Stored>,
    ) -> Result<Option<Vec<String>>, Refusal> {
        let Some(member) = &self.0.member else {
            return Ok(None);
        };
        let owners = member.sharing_with(asked, before.and_then(Stored::owners));
        let owners = owners.map_err(|unfit| {
            let reason = match unfit {
                Unfit::Nobody => {
                    "Non-admin user are not allowed to specify an empty set of backend roles."
                }
                Unfit::Foreign => {
                    "User specified backend roles that they don't have access to. Contact administrator"
                }
            };
            Refusal::status(403, reason)
        })?;
        Ok((owners != member.backend_roles).then_some(owners))
    }
}

/// The backend roles that the monitor or workflow in `body` is to be shared with.
pub(super) fn asked(body: &[u8]) -> Result<Option<Vec<String>>, OpenSearchError> {
    let mut body = parse(body)?;
    let roles = body.get_mut("rbac_roles").map(Value::take);
    serde_json::from_value(roles.unwrap_or_default())
        .map_err(|_| Refusal::bad("[rbac_roles] has to be a list of backend roles").into())
}

#[cfg(test)]
mod tests;
