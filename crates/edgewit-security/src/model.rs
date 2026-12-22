//! The five kinds of security configuration, in the shape OpenSearch's security plugin gives them (`config_version:
//! 2`): internal users, roles, role mappings, action groups and Dashboards tenants. Field names and defaults are the plugin's, so its YAML
//! files and its REST API's JSON read and write unchanged.
//! <https://docs.opensearch.org/latest/security/configuration/yaml/>

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// An internal user (`internal_users.yml`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InternalUser {
    /// The bcrypt hash of the password. The REST API never shows it: it answers `""`.
    pub hash: String,
    pub reserved: bool,
    pub hidden: bool,
    #[serde(rename = "static")]
    pub is_static: bool,
    pub backend_roles: Vec<String>,
    pub attributes: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Roles given to the user directly, without a role mapping.
    pub opendistro_security_roles: Vec<String>,
}

/// A role (`roles.yml`): what its members may do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Role {
    pub reserved: bool,
    pub hidden: bool,
    #[serde(rename = "static")]
    pub is_static: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Cluster actions, action groups or patterns.
    pub cluster_permissions: Vec<String>,
    pub index_permissions: Vec<IndexPermission>,
    /// The Dashboards tenants the role's users may read or write ([`crate::tenants`]).
    pub tenant_permissions: Vec<TenantPermission>,
}

/// One entry of a role's `index_permissions`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IndexPermission {
    pub index_patterns: Vec<String>,
    /// Document-level security: a query, as JSON text, that the documents of these indices must match to be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dls: Option<String>,
    /// Field-level security: the fields of these indices that can be read (`title`), or with `~`, those that cannot
    /// (`~ssn`).
    pub fls: Vec<String>,
    /// Field masking: the fields of these indices whose string values are shown hashed or rewritten
    /// ([`crate::mask`]).
    pub masked_fields: Vec<String>,
    pub allowed_actions: Vec<String>,
}

/// One entry of a role's `tenant_permissions`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TenantPermission {
    pub tenant_patterns: Vec<String>,
    pub allowed_actions: Vec<String>,
}

/// Who a role is given to (`roles_mapping.yml`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RoleMapping {
    pub reserved: bool,
    pub hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Users whose backend roles include any of these.
    pub backend_roles: Vec<String>,
    /// Requests from these hosts (IP addresses or patterns).
    pub hosts: Vec<String>,
    /// These users, by name or pattern.
    pub users: Vec<String>,
    /// Users whose backend roles include all of these.
    pub and_backend_roles: Vec<String>,
}

/// A named set of actions (`action_groups.yml`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActionGroup {
    pub reserved: bool,
    pub hidden: bool,
    #[serde(rename = "static")]
    pub is_static: bool,
    /// Actions, other action groups or patterns.
    pub allowed_actions: Vec<String>,
    /// `cluster`, `index`, `kibana` or `all`; informative only, as in OpenSearch.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A Dashboards tenant (`tenants.yml`): a named space of saved objects that roles' `tenant_permissions` share.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tenant {
    pub reserved: bool,
    pub hidden: bool,
    #[serde(rename = "static")]
    pub is_static: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// The whole security configuration: every user, role, mapping, action group and tenant, built-in ones included.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SecurityConfig {
    #[serde(rename = "internalusers")]
    pub internal_users: BTreeMap<String, InternalUser>,
    pub roles: BTreeMap<String, Role>,
    #[serde(rename = "rolesmapping")]
    pub roles_mapping: BTreeMap<String, RoleMapping>,
    #[serde(rename = "actiongroups")]
    pub action_groups: BTreeMap<String, ActionGroup>,
    pub tenants: BTreeMap<String, Tenant>,
}

impl SecurityConfig {
    /// This configuration without the built-in (static) roles, action groups and tenants: what is stored, since the built-in
    /// ones come with each version.
    #[must_use]
    pub fn without_static(&self) -> Self {
        Self {
            internal_users: self.internal_users.clone(),
            roles: keep(&self.roles, |role| !role.is_static),
            roles_mapping: self.roles_mapping.clone(),
            action_groups: keep(&self.action_groups, |group| !group.is_static),
            tenants: keep(&self.tenants, |tenant| !tenant.is_static),
        }
    }
}

fn keep<T: Clone>(map: &BTreeMap<String, T>, wanted: impl Fn(&T) -> bool) -> BTreeMap<String, T> {
    map.iter()
        .filter(|(_, value)| wanted(value))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// One kind of configuration: a file, a `_meta.type` and a REST API endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    InternalUsers,
    Roles,
    RolesMapping,
    ActionGroups,
    Tenants,
}

impl Kind {
    pub const ALL: [Self; 5] = [
        Self::InternalUsers,
        Self::Roles,
        Self::RolesMapping,
        Self::ActionGroups,
        Self::Tenants,
    ];

    /// The file in the security configuration directory, as OpenSearch names it.
    #[must_use]
    pub fn file_name(self) -> &'static str {
        match self {
            Self::InternalUsers => "internal_users.yml",
            Self::Roles => "roles.yml",
            Self::RolesMapping => "roles_mapping.yml",
            Self::ActionGroups => "action_groups.yml",
            Self::Tenants => "tenants.yml",
        }
    }

    /// The `_meta.type` of its file, which is also the REST API's path segment.
    #[must_use]
    pub fn meta_type(self) -> &'static str {
        match self {
            Self::InternalUsers => "internalusers",
            Self::Roles => "roles",
            Self::RolesMapping => "rolesmapping",
            Self::ActionGroups => "actiongroups",
            Self::Tenants => "tenants",
        }
    }

    /// What the REST API's messages call one entry (`"user 'kirk' not found."`).
    #[must_use]
    pub fn resource_name(self) -> &'static str {
        match self {
            Self::InternalUsers => "user",
            Self::Roles => "role",
            Self::RolesMapping => "rolesmapping",
            Self::ActionGroups => "actiongroup",
            Self::Tenants => "tenant",
        }
    }

    /// The kind whose REST API path segment is `segment`.
    #[must_use]
    pub fn from_segment(segment: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.meta_type() == segment)
    }
}
