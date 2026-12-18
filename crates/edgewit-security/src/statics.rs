//! The built-in roles and action groups: OpenSearch's `static_roles.yml` and `static_action_groups.yml`, unchanged.
//! They exist in every configuration, are marked `static`, are never stored, and cannot be defined or changed.

use std::{collections::BTreeMap, sync::LazyLock};

use crate::{
    files::{LoadError, parse},
    model::{ActionGroup, Kind, Role, SecurityConfig},
};

const ROLES: &str = include_str!("../static/static_roles.yml");
const ACTION_GROUPS: &str = include_str!("../static/static_action_groups.yml");

static STATIC_ROLES: LazyLock<BTreeMap<String, Role>> =
    LazyLock::new(|| parse(Kind::Roles, ROLES).unwrap_or_default());

static STATIC_ACTION_GROUPS: LazyLock<BTreeMap<String, ActionGroup>> =
    LazyLock::new(|| parse(Kind::ActionGroups, ACTION_GROUPS).unwrap_or_default());

/// The built-in roles.
#[must_use]
pub fn roles() -> &'static BTreeMap<String, Role> {
    &STATIC_ROLES
}

/// The built-in action groups.
#[must_use]
pub fn action_groups() -> &'static BTreeMap<String, ActionGroup> {
    &STATIC_ACTION_GROUPS
}

/// Adds the built-in roles and action groups to `config`.
///
/// # Errors
///
/// When `config` defines a role or an action group with a built-in name.
pub fn add(config: &mut SecurityConfig) -> Result<(), LoadError> {
    add_to(&mut config.roles, roles(), Kind::Roles)?;
    add_to(
        &mut config.action_groups,
        action_groups(),
        Kind::ActionGroups,
    )
}

fn add_to<T: Clone>(
    defined: &mut BTreeMap<String, T>,
    built_in: &BTreeMap<String, T>,
    kind: Kind,
) -> Result<(), LoadError> {
    if let Some(name) = built_in.keys().find(|name| defined.contains_key(*name)) {
        return Err(LoadError(format!(
            "{}: {} [{name}] is built in and cannot be defined",
            kind.file_name(),
            kind.resource_name()
        )));
    }
    defined.extend(
        built_in
            .iter()
            .map(|(name, entry)| (name.clone(), entry.clone())),
    );
    Ok(())
}

#[cfg(test)]
mod tests;
