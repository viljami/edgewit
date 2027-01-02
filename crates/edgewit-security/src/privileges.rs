//! What a set of roles allows: cluster actions, and actions on indices whose names match the roles' index patterns,
//! and what document- and field-level security leaves of those indices ([`Restriction`]). Action groups are expanded
//! here, recursively; a group that names itself, directly or not, adds nothing more.
//! <https://docs.opensearch.org/latest/security/access-control/permissions/>

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    mask,
    model::{ActionGroup, Role, SecurityConfig},
    pattern::{Pattern, Patterns},
    protection::{self, Protection},
    restriction::{self, Restriction},
    user::User,
};

/// The prefix of the permissions for the security REST API's admin endpoints. Only a role that lists one by itself
/// grants it: neither `*`, `cluster:*` nor an action group does, as in OpenSearch.
pub const REST_ADMIN: &str = "restapi:admin/";

/// A pattern no index name can match: index names cannot contain `"`.
const NOTHING: &str = "\"";

/// The compiled privileges of a user's roles.
#[derive(Debug, Clone, Default)]
pub struct Privileges {
    cluster: Patterns,
    rest_admin: Patterns,
    indices: Vec<IndexGrant>,
    /// The `tenant_permissions` entries: tenant patterns, and whether they grant writing.
    tenants: Vec<(Patterns, bool)>,
    roles: BTreeSet<String>,
    /// The salt and default algorithm of field masking.
    masking: mask::Config,
    /// The protected indices that are for others.
    closed: Patterns,
}

/// What holds for every user beside the roles.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    /// The salt and default algorithm of field masking.
    pub masking: mask::Config,
    pub protection: Protection,
}

/// One `index_permissions` entry: these actions on indices matching these patterns.
#[derive(Debug, Clone)]
struct IndexGrant {
    indices: Patterns,
    actions: Patterns,
    /// The `dls` query with the user's variables filled in, when the grant sets one.
    dls: Option<String>,
    /// The `fls` entries, empty when the grant sets none.
    fls: Vec<String>,
    /// The `masked_fields` entries, empty when the grant sets none.
    masked: Vec<String>,
}

impl Privileges {
    /// The privileges of `roles` in `config` for `user`, whose name and attributes fill the `${…}` variables of
    /// index patterns, under `shared`. Roles that do not exist add nothing.
    #[must_use]
    pub fn compile(
        config: &SecurityConfig,
        roles: BTreeSet<String>,
        user: &User,
        shared: &Rules,
    ) -> Self {
        let found: Vec<&Role> = roles
            .iter()
            .filter_map(|name| config.roles.get(name))
            .collect();
        Self::of(config, &found, roles, user, shared)
    }

    /// The privileges of `role`, which no configuration names, such as an API key's, with the action groups of
    /// `config`. Its subject has no named roles.
    #[must_use]
    pub fn of_role(config: &SecurityConfig, role: &Role, user: &User, shared: &Rules) -> Self {
        Self::of(config, &[role], BTreeSet::new(), user, shared)
    }

    fn of(
        config: &SecurityConfig,
        found: &[&Role],
        roles: BTreeSet<String>,
        user: &User,
        shared: &Rules,
    ) -> Self {
        let mut cluster = Vec::new();
        let mut rest_admin = Vec::new();
        let mut indices = Vec::new();
        let mut tenants = Vec::new();
        for role in found {
            for grant in &role.tenant_permissions {
                let patterns: Vec<String> = grant
                    .tenant_patterns
                    .iter()
                    .map(|pattern| substitute(pattern, user))
                    .collect();
                // As in OpenSearch, a grant writes when its actions include the saved objects' write permission, and
                // reads otherwise, whatever else they name.
                let write = grant
                    .allowed_actions
                    .iter()
                    .flat_map(|action| expand(&config.action_groups, action))
                    .any(|action| action == crate::tenants::WRITE_ACTION);
                tenants.push((Patterns::new(patterns.iter().map(String::as_str)), write));
            }
            for permission in &role.cluster_permissions {
                if permission.starts_with(REST_ADMIN) {
                    rest_admin.push(permission.clone());
                } else {
                    cluster.extend(expand(&config.action_groups, permission));
                }
            }
            for grant in &role.index_permissions {
                let patterns: Vec<String> = grant
                    .index_patterns
                    .iter()
                    .map(|pattern| substitute(pattern, user))
                    .collect();
                let actions: Vec<String> = grant
                    .allowed_actions
                    .iter()
                    .flat_map(|action| expand(&config.action_groups, action))
                    .collect();
                indices.push(IndexGrant {
                    indices: Patterns::new(patterns.iter().map(String::as_str)),
                    actions: Patterns::new(actions.iter().map(String::as_str)),
                    dls: grant
                        .dls
                        .as_deref()
                        .filter(|dls| !dls.trim().is_empty())
                        .map(|dls| restriction::substitute(dls, user)),
                    fls: grant.fls.clone(),
                    masked: grant.masked_fields.clone(),
                });
            }
        }
        Self {
            cluster: Patterns::new(cluster.iter().map(String::as_str)),
            rest_admin: Patterns::new(rest_admin.iter().map(String::as_str)),
            indices,
            tenants,
            closed: shared.protection.against(&roles),
            roles,
            masking: shared.masking.clone(),
        }
    }

    /// The roles these privileges come from.
    #[must_use]
    pub fn roles(&self) -> &BTreeSet<String> {
        &self.roles
    }

    /// Whether the cluster action `action` is allowed.
    #[must_use]
    pub fn allows_cluster(&self, action: &str) -> bool {
        if action.starts_with(REST_ADMIN) {
            self.rest_admin.matches(action)
        } else {
            self.cluster.matches(action)
        }
    }

    /// Whether `action` is allowed on the index, alias or data stream `name`.
    #[must_use]
    pub fn allows_index(&self, action: &str, name: &str) -> bool {
        self.indices
            .iter()
            .any(|grant| grant.indices.matches(name) && grant.actions.matches(action))
    }

    /// Whether a `tenant_permissions` entry names the tenant `name`: for writing when `write`, else for reading.
    #[must_use]
    pub fn allows_tenant(&self, name: &str, write: bool) -> bool {
        self.tenants
            .iter()
            .any(|(patterns, writes)| (*writes || !write) && patterns.matches(name))
    }

    /// Whether `action` is allowed on every index `requested` (a pattern that matched no index) could name.
    #[must_use]
    pub fn allows_pattern(&self, action: &str, requested: &str) -> bool {
        let requested = Pattern::new(requested);
        self.indices
            .iter()
            .any(|grant| grant.indices.covers(&requested) && grant.actions.matches(action))
    }
}

impl Privileges {
    /// Whether the index `name` is protected from `action`, which others may run on it.
    #[must_use]
    pub fn forbids(&self, action: &str, name: &str) -> bool {
        self.closed.matches(name) && protection::changes(action)
    }

    /// Whether any index is protected from this user.
    #[must_use]
    pub fn is_kept_out(&self) -> bool {
        !self.closed.is_empty()
    }

    /// Whether any grant sets document- or field-level security or field masking, on any index, or an index is
    /// protected from this user.
    #[must_use]
    pub fn restricts(&self) -> bool {
        self.is_kept_out() || self.hides()
    }

    /// Whether any grant sets document- or field-level security or field masking, on any index.
    #[must_use]
    pub fn hides(&self) -> bool {
        self.indices
            .iter()
            .any(|grant| grant.dls.is_some() || !grant.fls.is_empty() || !grant.masked.is_empty())
    }

    /// What document- and field-level security and field masking leave of the index named by any of `names` (its own
    /// name first, then its aliases), or `None` when they leave all of it. Every grant whose index patterns match one
    /// of the names counts, whatever its actions, as in OpenSearch: their `dls` queries are joined with OR, their `fls` rules
    /// show a field any one of them shows, and a field any of their `masked_fields` names is masked. A grant without
    /// one of these lifts it from the others only when `empty_lifts`
    /// (`plugins.security.dfm_empty_overrides_all: true`): one without `dls` shows every document, but hides the fields
    /// that its `fls` hides.
    ///
    /// A protected index that is for others has no documents.
    #[must_use]
    pub fn restriction(&self, names: &[&str], empty_lifts: bool) -> Option<Restriction> {
        if names.first().is_some_and(|name| self.closed.matches(name)) {
            return Some(Restriction {
                queries: vec![restriction::MATCH_NONE.to_owned()],
                ..Restriction::default()
            });
        }
        let mut out = Restriction {
            masking: self.masking.clone(),
            ..Restriction::default()
        };
        let mut lifted = (false, false, false);
        for grant in self
            .indices
            .iter()
            .filter(|grant| names.iter().any(|name| grant.indices.matches(name)))
        {
            match &grant.dls {
                Some(query) => out.queries.push(query.clone()),
                None => lifted.0 = empty_lifts,
            }
            if grant.fls.is_empty() {
                lifted.1 = empty_lifts;
            } else {
                out.fields.push(grant.fls.clone());
            }
            if grant.masked.is_empty() {
                lifted.2 = empty_lifts;
            } else {
                out.masks.push(grant.masked.clone());
            }
        }
        if lifted.0 {
            out.queries.clear();
        }
        if lifted.1 {
            out.fields.clear();
        }
        if lifted.2 {
            out.masks.clear();
        }
        (!out.is_empty()).then_some(out)
    }
}

/// The actions and action patterns `entry` stands for: itself, or the actions of the action group it names.
#[must_use]
pub fn expand(groups: &BTreeMap<String, ActionGroup>, entry: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    expand_into(groups, entry, &mut seen, &mut out);
    out
}

fn expand_into(
    groups: &BTreeMap<String, ActionGroup>,
    entry: &str,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<String>,
) {
    match groups.get(entry) {
        Some(group) => {
            if seen.insert(entry.to_owned()) {
                for action in &group.allowed_actions {
                    expand_into(groups, action, seen, out);
                }
            }
        }
        None => out.push(entry.to_owned()),
    }
}

/// Fills an index pattern's variables: `${user.name}` and `${user_name}`, `${user.roles}` (the backend roles, comma
/// separated) and `${attr.internal.<name>}` (an internal user's attribute, or
/// `${attr.jwt.<claim>}`). A pattern with a variable that has no value
/// matches nothing. A value with a wildcard (`*`, `?`) or a slash would widen the pattern, so the whole pattern
/// then matches nothing. In a regular expression (`/logs-${user.name}-\d+/`) a value stands for its own characters.
#[must_use]
pub fn substitute(pattern: &str, user: &User) -> String {
    if !pattern.contains("${") {
        return pattern.to_owned();
    }
    let roles = user.backend_roles.join(",");
    let mut variables = vec![
        ("${user.name}".to_owned(), user.name.as_str()),
        ("${user_name}".to_owned(), user.name.as_str()),
        ("${user.roles}".to_owned(), roles.as_str()),
    ];
    variables.extend(
        user.named_attributes()
            .map(|(name, value)| (format!("${{{name}}}"), value)),
    );
    let is_regex = pattern.starts_with('/');
    let mut out = pattern.to_owned();
    for (variable, value) in variables {
        if out.contains(&variable) {
            if value.contains(['*', '?', '/']) {
                return NOTHING.to_owned();
            }
            let value = if is_regex {
                regex::escape(value)
            } else {
                value.to_owned()
            };
            out = out.replace(&variable, &value);
        }
    }
    if out.contains("${") {
        return NOTHING.to_owned();
    }
    out
}

#[cfg(test)]
mod tests;
