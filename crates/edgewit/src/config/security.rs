//! `security.*` (ADR 0032): users, roles and role mappings as OpenSearch's security plugin has them. On by default,
//! as in OpenSearch (ADR 0038).

use std::path::PathBuf;

use edgewit_security::{
    apitoken, mask,
    password::{Policy, Shape, Strength},
    privileges::Rules,
    tenancy,
};
use serde::Deserialize;

pub use super::audit::{Audit, AuditType, Secret};
use super::{
    endpoints::Disabled,
    protection::{self, Authcz, ProtectedIndices},
};

/// `security.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Security {
    pub enabled: bool,
    /// The directory of `internal_users.yml`, `roles.yml`, `roles_mapping.yml`, `action_groups.yml` and `tenants.yml`, as
    /// OpenSearch's `config/opensearch-security`.
    pub config_dir: Option<PathBuf>,
    pub source: Source,
    /// `plugins.security.restapi.password_min_length`.
    pub password_min_length: Option<usize>,
    /// `plugins.security.restapi.password_score_based_validation_strength`.
    pub password_strength: Strength,
    /// `plugins.security.restapi.password_validation_regex`: what all of a new password must fit.
    pub password_validation_regex: Option<String>,
    /// `plugins.security.restapi.password_validation_error_message`: what one is told whose password does not.
    pub password_validation_error_message: Option<String>,
    /// `plugins.security.restapi.roles_enabled`: the roles that may use the security REST API.
    pub restapi_roles_enabled: Vec<String>,
    /// `plugins.security.restapi.endpoints_disabled`: what those roles may not ask of it (ADR 0515).
    pub restapi_endpoints_disabled: Disabled,
    /// `plugins.security.nodes_dn`: the names in the certificates of the nodes that may join (ADR 0474); those of every
    /// certificate of the authority when empty.
    pub nodes_dn: Vec<String>,
    /// `plugins.security.nodes_dn_dynamic_config_enabled`: whether `api/nodesdn` may add others.
    pub nodes_dn_dynamic_config_enabled: bool,
    /// `security.audit.*`: where audit events go (ADR 0076).
    pub audit: Audit,
    /// `security.compliance.*`.
    pub compliance: Compliance,
    /// `security.protected_indices.*` (ADR 0514).
    pub protected_indices: ProtectedIndices,
    /// `security.authcz.*`: who may act as whom (ADR 0514).
    pub authcz: Authcz,
    /// `security.masked_fields.*`: how roles' `masked_fields` hash (ADR 0040).
    pub masked_fields: MaskedFields,
    /// `security.api_tokens.*`: API keys (ADR 0089), the plugin's `config.dynamic.api_tokens`.
    pub api_tokens: ApiTokens,
    /// `security.dashboards.*`: Dashboards multitenancy (ADR 0091), the plugin's `config.dynamic.kibana`.
    pub dashboards: Dashboards,
    /// `security.kerberos.*`: this service in Kerberos (ADR 0313).
    pub kerberos: Kerberos,
}

/// `security.kerberos.*`, as the plugin has them in `opensearch.yml`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Kerberos {
    /// The names of this service, such as `HTTP/search.example.com`.
    pub acceptor_principal: Vec<String>,
    /// The keytab with its keys.
    pub acceptor_keytab_filepath: Option<PathBuf>,
}

/// `security.dashboards.*`, as the plugin's `config.yml` has them under `config.dynamic.kibana`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Dashboards {
    pub multitenancy_enabled: bool,
    pub private_tenant_enabled: bool,
    pub default_tenant: String,
    pub index: String,
    pub server_username: String,
}

impl Default for Dashboards {
    fn default() -> Self {
        let defaults = tenancy::Dashboards::default();
        Self {
            multitenancy_enabled: defaults.multitenancy_enabled,
            private_tenant_enabled: defaults.private_tenant_enabled,
            default_tenant: defaults.default_tenant,
            index: defaults.index,
            server_username: defaults.server_username,
        }
    }
}

impl Dashboards {
    /// The settings as the security crate takes them.
    #[must_use]
    pub fn settings(&self) -> tenancy::Dashboards {
        tenancy::Dashboards {
            multitenancy_enabled: self.multitenancy_enabled,
            private_tenant_enabled: self.private_tenant_enabled,
            default_tenant: self.default_tenant.clone(),
            index: self.index.clone(),
            server_username: self.server_username.clone(),
            ..tenancy::Dashboards::default()
        }
    }
}

/// `security.api_tokens.*`, as the plugin's `config.yml` has them under `config.dynamic.api_tokens`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApiTokens {
    /// Off by default, as in OpenSearch.
    pub enabled: bool,
    /// The most tokens, revoked ones included.
    pub max_tokens: usize,
    /// The longest a token may live; 0 allows tokens that never expire.
    pub max_duration_seconds: u64,
}

impl Default for ApiTokens {
    fn default() -> Self {
        let settings = apitoken::Settings::default();
        Self {
            enabled: settings.enabled,
            max_tokens: settings.max_tokens,
            max_duration_seconds: settings.max_duration_seconds,
        }
    }
}

impl ApiTokens {
    /// The settings as the security crate takes them.
    #[must_use]
    pub fn settings(&self) -> apitoken::Settings {
        apitoken::Settings {
            enabled: self.enabled,
            max_tokens: self.max_tokens,
            max_duration_seconds: self.max_duration_seconds,
        }
    }
}

/// `security.compliance.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Compliance {
    /// `plugins.security.compliance.salt`: what field masking hashes with; its first 16 bytes count. OpenSearch's
    /// default when unset, which anyone can read, so a hash of a guessable value can be guessed.
    pub salt: Option<Secret>,
    /// `plugins.security.compliance.immutable_indices`: the indices that take new documents and no other change.
    pub immutable_indices: Vec<String>,
}

/// `security.masked_fields.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MaskedFields {
    /// `plugins.security.masked_fields.algorithm.default`: the hash of a `masked_fields` entry that names none, by its
    /// Java name (`SHA-256`), or `BLAKE2B_LEGACY_DEFAULT`; `BLAKE2b` when unset.
    pub algorithm: Option<String>,
}

impl Default for Security {
    fn default() -> Self {
        Self {
            enabled: true,
            config_dir: None,
            source: Source::default(),
            password_min_length: None,
            password_strength: Strength::default(),
            password_validation_regex: None,
            password_validation_error_message: None,
            restapi_roles_enabled: vec![
                "all_access".to_owned(),
                "security_rest_api_access".to_owned(),
            ],
            restapi_endpoints_disabled: Disabled::default(),
            nodes_dn: Vec::new(),
            nodes_dn_dynamic_config_enabled: false,
            audit: Audit::default(),
            compliance: Compliance::default(),
            protected_indices: ProtectedIndices::default(),
            authcz: Authcz::default(),
            masked_fields: MaskedFields::default(),
            api_tokens: ApiTokens::default(),
            dashboards: Dashboards::default(),
            kerberos: Kerberos::default(),
        }
    }
}

impl Security {
    /// The policy for passwords set through the REST API. Its [`Shape`] is made for as long as the node runs.
    ///
    /// # Errors
    ///
    /// Why `password_validation_regex` is no regular expression.
    pub fn policy(&self) -> Result<Policy, String> {
        let shape = self.shape()?;
        Ok(Policy {
            min_length: self.password_min_length,
            strength: self.password_strength,
            shape: shape.map(|shape| &*Box::leak(Box::new(shape))),
        })
    }

    fn shape(&self) -> Result<Option<Shape>, String> {
        let message = self.password_validation_error_message.as_deref();
        let pattern = self.password_validation_regex.as_deref();
        pattern
            .filter(|pattern| !pattern.is_empty())
            .map(|pattern| protection::shape(pattern, message))
            .transpose()
    }

    /// What holds for every user beside the roles.
    ///
    /// # Errors
    ///
    /// Those of [`Security::masking`].
    pub fn rules(&self) -> Result<Rules, String> {
        Ok(Rules {
            masking: self.masking()?,
            protection: self.protected_indices.protection(),
        })
    }

    /// How roles' `masked_fields` hash: the salt and the default algorithm.
    ///
    /// # Errors
    ///
    /// Why the salt or the algorithm cannot be used.
    pub fn masking(&self) -> Result<mask::Config, String> {
        let salt = self
            .compliance
            .salt
            .as_ref()
            .map_or(mask::DEFAULT_SALT, |salt| salt.0.as_str());
        mask::Config::new(salt, self.masked_fields.algorithm.as_deref())
    }
}

/// `security.source`: where the configuration in force lives.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// In `data_dir`, changed through the REST API. `config_dir` seeds it on the first start, as OpenSearch's
    /// security index is seeded from its files.
    #[default]
    Api,
    /// The files in `config_dir`, read at every start; the REST API only reads.
    Files,
}

/// Why `security.*` cannot work with the rest of the configuration: the key at fault and the reason.
#[must_use]
pub fn check(
    security: &Security,
    clustered: bool,
    transport_tls: bool,
) -> Option<(&'static str, String)> {
    if !security.enabled {
        let has_names = !security.nodes_dn.is_empty() || security.nodes_dn_dynamic_config_enabled;
        return has_names.then(|| ("security.nodes_dn", "needs security.enabled".to_owned()));
    }
    if let Err(reason) = security.masking() {
        let key = if reason.contains("salt") {
            "security.compliance.salt"
        } else {
            "security.masked_fields.algorithm"
        };
        return Some((key, reason));
    }
    if let Err(reason) = security.shape() {
        return Some(("security.password_validation_regex", reason));
    }
    let enabled = &security.restapi_roles_enabled;
    let mut limited = security.restapi_endpoints_disabled.roles();
    if let Some(role) = limited.find(|&role| !enabled.iter().any(|one| one == role)) {
        return Some((
            "security.restapi_endpoints_disabled",
            format!("[{role}] is not one of security.restapi_roles_enabled"),
        ));
    }
    if security.source == Source::Files && security.config_dir.is_none() {
        return Some((
            "security.config_dir",
            "is needed with security.source = \"files\"".to_owned(),
        ));
    }
    if !clustered {
        return None;
    }
    // Nodes authenticate each other with certificates, users with passwords, as in OpenSearch: a user's
    // credentials never open the transport.
    (!transport_tls).then(|| {
        (
            "security.enabled",
            "needs transport.tls.* in a cluster: nodes authenticate each other with mutual TLS"
                .to_owned(),
        )
    })
}

#[cfg(test)]
mod tests;
