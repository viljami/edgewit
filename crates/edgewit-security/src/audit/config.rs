//! The audit configuration: `audit.yml` (`_meta: {type: audit, config_version: 2}` and `config:`) and the body of the
//! audit REST API, with the plugin's fields and defaults (`AuditConfig`, `AuditConfig.Filter`, `ComplianceConfig`).
//!
//! A missing field takes the plugin's default. The categories follow its rules for the deprecated per-layer lists:
//! `disabled_categories` defaults to [`DEFAULT_DISABLED`] only when none of the three lists is given, and a per-layer
//! list that is left out defaults to the old per-layer default only when the other per-layer list is given and
//! `disabled_categories` is not. `[NONE]` is an empty list, for categories and ignored users alike. An unknown field or
//! category is refused, as the plugin refuses it.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Category;
use crate::files::{LoadError, check_meta};

/// The file in `security.config_dir`, and its `_meta.type`.
pub const FILE: &str = "audit.yml";
const META_TYPE: &str = "audit";

/// The audit configuration OpenSearch ships (`config/audit.yml`), used when there is no file.
const SHIPPED: &str = include_str!("../../static/audit.yml");

/// The categories `disabled_categories` holds when no list is given (`SECURITY_AUDIT_DISABLED_CATEGORIES_DEFAULT`).
pub const DEFAULT_DISABLED: [Category; 7] = [
    Category::Authenticated,
    Category::GrantedPrivileges,
    Category::ClusterSettingsChanged,
    Category::IndexSettingsChanged,
    Category::ResourceAccessGranted,
    Category::ResourceAccessDenied,
    Category::ResourceSharingChanged,
];

/// The user ignored when no list is given: OpenSearch Dashboards' own server user.
const DEFAULT_IGNORED_USER: &str = "kibanaserver";

/// `config` of `audit.yml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditConfig {
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub audit: Filter,
    #[serde(default)]
    pub compliance: Compliance,
}

impl Default for AuditConfig {
    /// The configuration OpenSearch ships: enabled, with `AUTHENTICATED`, `GRANTED_PRIVILEGES` and the settings
    /// categories disabled, `kibanaserver` ignored, and compliance logging of security changes.
    fn default() -> Self {
        parse(SHIPPED).unwrap_or_else(|_| Self {
            enabled: true,
            audit: Filter::default(),
            compliance: Compliance::default(),
        })
    }
}

/// Parses `audit.yml`.
///
/// # Errors
///
/// Text that is not YAML, a missing or wrong `_meta`, an unknown field or category.
pub fn parse(text: &str) -> Result<AuditConfig, LoadError> {
    let mut file: BTreeMap<String, Value> = serde_saphyr::from_str::<Option<_>>(text)
        .map_err(|err| LoadError(format!("{FILE} is not valid YAML: {err}")))?
        .unwrap_or_default();
    check_meta(FILE, META_TYPE, file.remove("_meta"))?;
    let config = file.remove("config").unwrap_or(Value::Null);
    if let Some(other) = file.keys().next() {
        return Err(LoadError(format!(
            "{FILE}: unknown field [{other}], expected _meta and config"
        )));
    }
    from_value(config).map_err(|err| LoadError(format!("{FILE}: config: {err}")))
}

/// Reads the configuration from JSON, as the REST API and the stored file hold it. `null` is every default.
///
/// # Errors
///
/// An unknown field or category, or a field of the wrong type.
pub fn from_value(value: Value) -> Result<AuditConfig, String> {
    if value.is_null() {
        return from_value(Value::Object(serde_json::Map::new()));
    }
    serde_json::from_value(value).map_err(|err| err.to_string())
}

fn yes() -> bool {
    true
}

/// `config.audit`: which events are recorded and what they hold. Its switches are grouped in [`Layers`] and
/// [`Detail`], written flat as the plugin writes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawFilter")]
pub struct Filter {
    #[serde(flatten)]
    pub layers: Layers,
    #[serde(flatten)]
    pub detail: Detail,
    pub exclude_sensitive_headers: bool,
    pub ignore_users: Vec<String>,
    pub ignore_requests: Vec<String>,
    pub ignore_headers: Vec<String>,
    pub ignore_url_params: Vec<String>,
    pub disabled_categories: BTreeSet<Category>,
    pub disabled_rest_categories: BTreeSet<Category>,
    pub disabled_transport_categories: BTreeSet<Category>,
}

/// Which layers record events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Layers {
    pub enable_rest: bool,
    pub enable_transport: bool,
}

/// What events hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Detail {
    pub log_request_body: bool,
    pub resolve_indices: bool,
    pub resolve_bulk_requests: bool,
}

impl Default for Filter {
    /// The plugin's defaults: both layers, bodies and indices logged, sensitive headers left out, `kibanaserver`
    /// ignored and [`DEFAULT_DISABLED`] disabled.
    fn default() -> Self {
        Self {
            layers: Layers {
                enable_rest: true,
                enable_transport: true,
            },
            detail: Detail {
                log_request_body: true,
                resolve_indices: true,
                resolve_bulk_requests: false,
            },
            exclude_sensitive_headers: true,
            ignore_users: vec![DEFAULT_IGNORED_USER.to_owned()],
            ignore_requests: Vec::new(),
            ignore_headers: Vec::new(),
            ignore_url_params: Vec::new(),
            disabled_categories: DEFAULT_DISABLED.into_iter().collect(),
            disabled_rest_categories: BTreeSet::new(),
            disabled_transport_categories: BTreeSet::new(),
        }
    }
}

/// `config.audit` as written: absent fields stay absent until the plugin's rules fill them.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFilter {
    enable_rest: Option<bool>,
    enable_transport: Option<bool>,
    resolve_bulk_requests: Option<bool>,
    log_request_body: Option<bool>,
    resolve_indices: Option<bool>,
    exclude_sensitive_headers: Option<bool>,
    ignore_users: Option<Vec<String>>,
    ignore_requests: Option<Vec<String>>,
    ignore_headers: Option<Vec<String>>,
    ignore_url_params: Option<Vec<String>>,
    disabled_categories: Option<Vec<String>>,
    disabled_rest_categories: Option<Vec<String>>,
    disabled_transport_categories: Option<Vec<String>>,
    /// Accepted and dropped, as the plugin replaces both with its node settings, which Edgewit does not have.
    #[serde(rename = "body_logging_exclusions")]
    _body_logging_exclusions: Option<Vec<String>>,
    #[serde(rename = "action_groups")]
    _action_groups: Option<BTreeMap<String, Value>>,
}

impl TryFrom<RawFilter> for Filter {
    type Error = String;

    fn try_from(raw: RawFilter) -> Result<Self, String> {
        let unified = raw.disabled_categories.is_some();
        let split =
            raw.disabled_rest_categories.is_some() || raw.disabled_transport_categories.is_some();
        let defaults: Vec<String> = DEFAULT_DISABLED
            .iter()
            .map(|c| c.name().to_owned())
            .collect();
        // The old per-layer defaults: the REST one never held the settings categories, which only the transport layer
        // records.
        let legacy = !unified && split;
        let rest_default: Vec<String> = defaults
            .iter()
            .filter(|name| !name.ends_with("_SETTINGS_CHANGED"))
            .cloned()
            .collect();
        let disabled_categories = categories(
            &raw.disabled_categories
                .unwrap_or_else(|| if split { Vec::new() } else { defaults.clone() }),
        )?;
        let disabled_rest_categories = categories(
            &raw.disabled_rest_categories
                .unwrap_or_else(|| if legacy { rest_default } else { Vec::new() }),
        )?;
        let disabled_transport_categories = categories(
            &raw.disabled_transport_categories
                .unwrap_or_else(|| if legacy { defaults } else { Vec::new() }),
        )?;
        let ignore_users = raw
            .ignore_users
            .unwrap_or_else(|| vec![DEFAULT_IGNORED_USER.to_owned()]);
        Ok(Self {
            layers: Layers {
                enable_rest: raw.enable_rest.unwrap_or(true),
                enable_transport: raw.enable_transport.unwrap_or(true),
            },
            detail: Detail {
                log_request_body: raw.log_request_body.unwrap_or(true),
                resolve_indices: raw.resolve_indices.unwrap_or(true),
                resolve_bulk_requests: raw.resolve_bulk_requests.unwrap_or(false),
            },
            exclude_sensitive_headers: raw.exclude_sensitive_headers.unwrap_or(true),
            ignore_users: if is_none_list(&ignore_users) {
                Vec::new()
            } else {
                ignore_users
            },
            ignore_requests: raw.ignore_requests.unwrap_or_default(),
            ignore_headers: raw.ignore_headers.unwrap_or_default(),
            ignore_url_params: raw.ignore_url_params.unwrap_or_default(),
            disabled_categories,
            disabled_rest_categories,
            disabled_transport_categories,
        })
    }
}

/// `[NONE]`: nothing.
fn is_none_list(list: &[String]) -> bool {
    matches!(list, [only] if only.eq_ignore_ascii_case("NONE"))
}

fn categories(names: &[String]) -> Result<BTreeSet<Category>, String> {
    if is_none_list(names) {
        return Ok(BTreeSet::new());
    }
    names
        .iter()
        .map(|name| {
            name.parse()
                .map_err(|err: super::UnknownCategory| err.to_string())
        })
        .collect()
}

/// `config.compliance`: compliance logging. Edgewit keeps these settings; it records their events from milestone 2
/// of ADR 0074 on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "RawCompliance")]
pub struct Compliance {
    pub enabled: bool,
    pub external_config: bool,
    pub internal_config: bool,
    #[serde(flatten)]
    pub read: ComplianceRead,
    #[serde(flatten)]
    pub write: ComplianceWrite,
}

/// The compliance settings for reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComplianceRead {
    pub read_metadata_only: bool,
    pub read_watched_fields: BTreeMap<String, Vec<String>>,
    pub read_ignore_users: Vec<String>,
}

/// The compliance settings for writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComplianceWrite {
    pub write_metadata_only: bool,
    pub write_log_diffs: bool,
    pub write_watched_indices: Vec<String>,
    pub write_ignore_users: Vec<String>,
}

impl Default for Compliance {
    /// The plugin's defaults (`ComplianceConfig.from`).
    fn default() -> Self {
        RawCompliance::default().into()
    }
}

/// `config.compliance` as written.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCompliance {
    enabled: Option<bool>,
    external_config: Option<bool>,
    internal_config: Option<bool>,
    read_metadata_only: Option<bool>,
    read_watched_fields: Option<BTreeMap<String, Vec<String>>>,
    read_ignore_users: Option<Vec<String>>,
    write_metadata_only: Option<bool>,
    write_log_diffs: Option<bool>,
    write_watched_indices: Option<Vec<String>>,
    write_ignore_users: Option<Vec<String>>,
}

impl From<RawCompliance> for Compliance {
    fn from(raw: RawCompliance) -> Self {
        let ignored = || vec![DEFAULT_IGNORED_USER.to_owned()];
        Self {
            enabled: raw.enabled.unwrap_or(true),
            external_config: raw.external_config.unwrap_or(false),
            internal_config: raw.internal_config.unwrap_or(false),
            read: ComplianceRead {
                read_metadata_only: raw.read_metadata_only.unwrap_or(false),
                read_watched_fields: raw.read_watched_fields.unwrap_or_default(),
                read_ignore_users: raw.read_ignore_users.unwrap_or_else(ignored),
            },
            write: ComplianceWrite {
                write_metadata_only: raw.write_metadata_only.unwrap_or(false),
                write_log_diffs: raw.write_log_diffs.unwrap_or(false),
                write_watched_indices: raw.write_watched_indices.unwrap_or_default(),
                write_ignore_users: raw.write_ignore_users.unwrap_or_else(ignored),
            },
        }
    }
}

#[cfg(test)]
mod tests;
