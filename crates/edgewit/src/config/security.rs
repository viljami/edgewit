//! `security.*` (ADR 0032): users, roles and role mappings as OpenSearch's security plugin has them. On by default,
//! as in OpenSearch (ADR 0038).

use std::path::PathBuf;

use edgewit_security::password::{Policy, Strength};
use serde::Deserialize;

/// `security.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Security {
    pub enabled: bool,
    /// The directory of `internal_users.yml`, `roles.yml`, `roles_mapping.yml` and `action_groups.yml`, as
    /// OpenSearch's `config/opensearch-security`.
    pub config_dir: Option<PathBuf>,
    pub source: Source,
    /// `plugins.security.restapi.password_min_length`.
    pub password_min_length: Option<usize>,
    /// `plugins.security.restapi.password_score_based_validation_strength`.
    pub password_strength: Strength,
    /// `plugins.security.restapi.roles_enabled`: the roles that may use the security REST API.
    pub restapi_roles_enabled: Vec<String>,
    /// `security.audit.*`: where audit events go (ADR 0074).
    pub audit: Audit,
}

/// `security.audit.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Audit {
    /// `plugins.security.audit.type`.
    #[serde(rename = "type")]
    pub kind: AuditType,
    /// `plugins.security.audit.config.index`: the index of `internal_opensearch`, a Joda date pattern.
    pub index: String,
}

impl Default for Audit {
    fn default() -> Self {
        Self {
            kind: AuditType::None,
            index: "'security-auditlog-'YYYY.MM.dd".to_owned(),
        }
    }
}

/// Where audit events go. Unset, as in OpenSearch, nothing is recorded.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditType {
    #[default]
    None,
    /// The daily audit index of this cluster.
    InternalOpensearch,
    /// Standard output.
    Debug,
    /// The server log, target `audit`.
    Log4j,
}

impl Default for Security {
    fn default() -> Self {
        Self {
            enabled: true,
            config_dir: None,
            source: Source::default(),
            password_min_length: None,
            password_strength: Strength::default(),
            restapi_roles_enabled: vec![
                "all_access".to_owned(),
                "security_rest_api_access".to_owned(),
            ],
            audit: Audit::default(),
        }
    }
}

impl Security {
    /// The policy for passwords set through the REST API.
    #[must_use]
    pub fn policy(&self) -> Policy {
        Policy {
            min_length: self.password_min_length,
            strength: self.password_strength,
        }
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
        return None;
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
    if security.source == Source::Api {
        return Some((
            "security.source",
            "must be \"files\" in a cluster for now, with the same files on every node".to_owned(),
        ));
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
