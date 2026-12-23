//! Audit logging as OpenSearch's security plugin has it (ADR 0076): the configuration of `audit.yml` and the audit
//! REST API ([`config`]), which events it lets through ([`rules`]), and the events themselves with the plugin's field
//! names ([`event`]), the compliance events of watched documents ([`compliance`]), and what the event of the node's own
//! configuration shows ([`external`]). No I/O: the server decides where events go (`security.audit.type`).
//! <https://docs.opensearch.org/latest/security/audit-logs/index/>

pub mod compliance;
pub mod config;
pub mod diff;
pub mod event;
pub mod external;
pub mod internal;
pub mod json;
pub mod request_type;
pub mod rules;
pub mod settings;

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub use config::{AuditConfig, Compliance, Filter};
pub use event::{Event, Node};
pub use rules::Rules;

/// What an event records: the plugin's `AuditCategory`, by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    BadHeaders,
    FailedLogin,
    MissingPrivileges,
    GrantedPrivileges,
    OpendistroSecurityIndexAttempt,
    SslException,
    Authenticated,
    IndexEvent,
    ComplianceDocRead,
    ComplianceDocWrite,
    ComplianceExternalConfig,
    ComplianceInternalConfigRead,
    ComplianceInternalConfigWrite,
    ClusterSettingsChanged,
    IndexSettingsChanged,
    ApiTokenWrite,
    RequestAudit,
    TransportAudit,
    ResourceAccessGranted,
    ResourceAccessDenied,
    ResourceSharingChanged,
}

/// Every category with its name.
const NAMES: [(Category, &str); 21] = [
    (Category::BadHeaders, "BAD_HEADERS"),
    (Category::FailedLogin, "FAILED_LOGIN"),
    (Category::MissingPrivileges, "MISSING_PRIVILEGES"),
    (Category::GrantedPrivileges, "GRANTED_PRIVILEGES"),
    (
        Category::OpendistroSecurityIndexAttempt,
        "OPENDISTRO_SECURITY_INDEX_ATTEMPT",
    ),
    (Category::SslException, "SSL_EXCEPTION"),
    (Category::Authenticated, "AUTHENTICATED"),
    (Category::IndexEvent, "INDEX_EVENT"),
    (Category::ComplianceDocRead, "COMPLIANCE_DOC_READ"),
    (Category::ComplianceDocWrite, "COMPLIANCE_DOC_WRITE"),
    (
        Category::ComplianceExternalConfig,
        "COMPLIANCE_EXTERNAL_CONFIG",
    ),
    (
        Category::ComplianceInternalConfigRead,
        "COMPLIANCE_INTERNAL_CONFIG_READ",
    ),
    (
        Category::ComplianceInternalConfigWrite,
        "COMPLIANCE_INTERNAL_CONFIG_WRITE",
    ),
    (Category::ClusterSettingsChanged, "CLUSTER_SETTINGS_CHANGED"),
    (Category::IndexSettingsChanged, "INDEX_SETTINGS_CHANGED"),
    (Category::ApiTokenWrite, "API_TOKEN_WRITE"),
    (Category::RequestAudit, "REQUEST_AUDIT"),
    (Category::TransportAudit, "TRANSPORT_AUDIT"),
    (Category::ResourceAccessGranted, "RESOURCE_ACCESS_GRANTED"),
    (Category::ResourceAccessDenied, "RESOURCE_ACCESS_DENIED"),
    (Category::ResourceSharingChanged, "RESOURCE_SHARING_CHANGED"),
];

impl Category {
    /// The plugin's name, `FAILED_LOGIN`.
    #[must_use]
    pub fn name(self) -> &'static str {
        NAMES
            .iter()
            .find(|(category, _)| *category == self)
            .map_or("", |(_, name)| name)
    }

    /// The categories the audit REST API may disable on the REST layer (`AuditApiAction`).
    pub const REST: [Self; 9] = [
        Self::BadHeaders,
        Self::SslException,
        Self::Authenticated,
        Self::FailedLogin,
        Self::GrantedPrivileges,
        Self::MissingPrivileges,
        Self::ResourceAccessGranted,
        Self::ResourceAccessDenied,
        Self::ResourceSharingChanged,
    ];

    /// The categories the audit REST API may disable on the transport layer.
    pub const TRANSPORT: [Self; 13] = [
        Self::BadHeaders,
        Self::SslException,
        Self::Authenticated,
        Self::FailedLogin,
        Self::GrantedPrivileges,
        Self::MissingPrivileges,
        Self::IndexEvent,
        Self::OpendistroSecurityIndexAttempt,
        Self::ClusterSettingsChanged,
        Self::IndexSettingsChanged,
        Self::ResourceAccessGranted,
        Self::ResourceAccessDenied,
        Self::ResourceSharingChanged,
    ];
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A name that is not a category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownCategory(pub String);

impl fmt::Display for UnknownCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown audit category [{}]", self.0)
    }
}

impl FromStr for Category {
    type Err = UnknownCategory;

    /// A name in any case, as the plugin upper-cases it first.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let upper = text.to_ascii_uppercase();
        NAMES
            .iter()
            .find(|(_, name)| *name == upper)
            .map(|(category, _)| *category)
            .ok_or_else(|| UnknownCategory(text.to_owned()))
    }
}

impl Serialize for Category {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Category {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Where an event was recorded, or where its request came from: `audit_request_layer` and `audit_request_origin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Rest,
    Transport,
}

impl Origin {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Rest => "REST",
            Self::Transport => "TRANSPORT",
        }
    }
}

#[cfg(test)]
mod tests;
