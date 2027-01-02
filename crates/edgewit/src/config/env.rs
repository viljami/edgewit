//! `EDGEWIT_*` environment variables: `EDGEWIT_` + the dotted key in upper case, `__` per nesting level (spec §6).
//! The OpenSearch Docker image's own variables for the cluster settings (`cluster.name=…`, `discovery.type=…`,
//! `node.attr.zone=…`) are read too, under the `EDGEWIT_*` ones (ADR 0019).

use std::collections::HashMap;

use toml::{Table, Value};

use super::{ConfigError, KEYS, monitor, request_cache};

const PREFIX: &str = "EDGEWIT_";
/// Names the config file; not a key.
const CONFIG: &str = "EDGEWIT_CONFIG";
/// The token of Edgewit 2's own auth, removed in 3.0 (ADR 0038).
const AUTH_TOKEN: &str = "EDGEWIT_AUTH_TOKEN";
/// The prefix of the variables of the removed `auth.*` keys.
const AUTH_KEYS: &str = "EDGEWIT_AUTH__";
// Read by security on its first start (ADR 0032), never part of the config and never echoed.
use crate::security::INITIAL_ADMIN_ENV as INITIAL_ADMIN_PASSWORD;
/// The keys whose value is a list; an environment variable gives them comma-separated.
const LIST_KEYS: &[&str] = &[
    "node.roles",
    "discovery.seed_hosts",
    "cluster.initial_cluster_manager_nodes",
    "path.repo",
    "ml.host_deny_list",
    "notifications.host_deny_list",
    "reindex.remote.allowlist",
    "reindex.ssl.certificate_authorities",
    "security.restapi_roles_enabled",
    "security.protected_indices.indices",
    "security.protected_indices.roles",
    "security.compliance.immutable_indices",
    "security.kerberos.acceptor_principal",
    "security.audit.http_endpoints",
    "plugins.sidecars",
];

/// The key whose value is a list with `;` between its items, because the names in certificates have commas.
const NAMES_KEY: &str = "security.nodes_dn";

/// The OpenSearch Docker image's variables Edgewit reads, by the key each sets. `cluster.initial_master_nodes` is the
/// deprecated name of `cluster.initial_cluster_manager_nodes`.
const OPENSEARCH_VARS: &[(&str, &str)] = &[
    ("cluster.name", "cluster.name"),
    ("node.name", "node.name"),
    ("node.roles", "node.roles"),
    ("node.search.cache.size", "node.search.cache.size"),
    ("discovery.type", "discovery.type"),
    ("discovery.seed_hosts", "discovery.seed_hosts"),
    (
        "cluster.initial_cluster_manager_nodes",
        "cluster.initial_cluster_manager_nodes",
    ),
    (
        "cluster.initial_master_nodes",
        "cluster.initial_cluster_manager_nodes",
    ),
    ("transport.port", "transport.port"),
    ("transport.host", "transport.host"),
    ("transport.publish_host", "transport.publish_host"),
    ("path.repo", "path.repo"),
    ("path.analysis", "path.analysis"),
    // Edgewit's own: whoever writes them as the others would think that the files are encrypted.
    ("encryption.key_file", "encryption.key_file"),
    ("encryption.old_key_file", "encryption.old_key_file"),
    (
        "encryption.repository_key_file",
        "encryption.repository_key_file",
    ),
    (
        "encryption.repository_read_key_file",
        "encryption.repository_read_key_file",
    ),
    ("encryption.decrypt", "encryption.decrypt"),
    ("ingest.geoip.database_path", "ingest.geoip.database_path"),
    (
        "opensearch.notifications.core.http.host_deny_list",
        "notifications.host_deny_list",
    ),
    ("reindex.remote.allowlist", "reindex.remote.allowlist"),
    (
        "reindex.ssl.certificate_authorities",
        "reindex.ssl.certificate_authorities",
    ),
    (
        "indexing_pressure.memory.limit",
        "indexing_pressure.memory.limit",
    ),
    (request_cache::SETTING, request_cache::SETTING),
    (monitor::SETTING, monitor::SETTING),
    ("thread_pool.search.size", "thread_pool.search.size"),
    (
        "thread_pool.search.queue_size",
        "thread_pool.search.queue_size",
    ),
    ("plugins.security.audit.type", "security.audit.type"),
    (
        "plugins.security.audit.config.index",
        "security.audit.index",
    ),
    (
        "plugins.security.audit.config.http_endpoints",
        "security.audit.http_endpoints",
    ),
    (
        "plugins.security.audit.config.enable_ssl",
        "security.audit.enable_ssl",
    ),
    (
        "plugins.security.audit.config.verify_hostnames",
        "security.audit.verify_hostnames",
    ),
    (
        "plugins.security.audit.config.enable_ssl_client_auth",
        "security.audit.enable_ssl_client_auth",
    ),
    (
        "plugins.security.audit.config.pemtrustedcas_filepath",
        "security.audit.pemtrustedcas_filepath",
    ),
    (
        "plugins.security.audit.config.pemcert_filepath",
        "security.audit.pemcert_filepath",
    ),
    (
        "plugins.security.audit.config.pemkey_filepath",
        "security.audit.pemkey_filepath",
    ),
    (
        "plugins.security.audit.config.username",
        "security.audit.username",
    ),
    ("plugins.security.nodes_dn", NAMES_KEY),
    (
        "plugins.security.nodes_dn_dynamic_config_enabled",
        "security.nodes_dn_dynamic_config_enabled",
    ),
    (
        "plugins.security.kerberos.acceptor_principal",
        "security.kerberos.acceptor_principal",
    ),
    (
        "plugins.security.kerberos.acceptor_keytab_filepath",
        "security.kerberos.acceptor_keytab_filepath",
    ),
    (
        "plugins.security.compliance.salt",
        "security.compliance.salt",
    ),
    (
        "plugins.security.compliance.immutable_indices",
        "security.compliance.immutable_indices",
    ),
    (
        "plugins.security.protected_indices.enabled",
        "security.protected_indices.enabled",
    ),
    (
        "plugins.security.protected_indices.indices",
        "security.protected_indices.indices",
    ),
    (
        "plugins.security.protected_indices.roles",
        "security.protected_indices.roles",
    ),
    (
        "plugins.security.restapi.password_validation_regex",
        "security.password_validation_regex",
    ),
    (
        "plugins.security.restapi.password_validation_error_message",
        "security.password_validation_error_message",
    ),
    (
        "plugins.security.masked_fields.algorithm.default",
        "security.masked_fields.algorithm",
    ),
    (
        "plugins.security.audit.config.password",
        "security.audit.password",
    ),
    (
        "plugins.security.audit.config.webhook.url",
        "security.audit.webhook.url",
    ),
    (
        "plugins.security.audit.config.webhook.format",
        "security.audit.webhook.format",
    ),
    (
        "plugins.security.audit.config.webhook.ssl.verify",
        "security.audit.webhook.ssl.verify",
    ),
    (
        "plugins.security.audit.config.webhook.ssl.pemtrustedcas_filepath",
        "security.audit.webhook.ssl.pemtrustedcas_filepath",
    ),
];

/// The OpenSearch Docker image's switch for its security plugin: `true` turns security off.
const DISABLE_SECURITY_PLUGIN: &str = "DISABLE_SECURITY_PLUGIN";

/// OpenSearch's setting that turns its security plugin off, as the Docker image takes settings from the environment.
const SECURITY_DISABLED: &str = "plugins.security.disabled";

/// The prefix of the OpenSearch Docker image's node attribute variables (`node.attr.zone=a`).
const NODE_ATTR: &str = "node.attr.";

/// The prefix of OpenSearch's variables that say whom a user may act as, and of Edgewit's own; the rest is the user's
/// name, in lower case in Edgewit's.
const IMPERSONATION: [&str; 2] = [
    "plugins.security.authcz.rest_impersonation_user.",
    "EDGEWIT_SECURITY__AUTHCZ__REST_IMPERSONATION_USER__",
];

/// The numeric and boolean keys; every other key in `KEYS` is a string or a path.
const TOML_TYPED_KEYS: &[&str] = &[
    "security.nodes_dn_dynamic_config_enabled",
    "security.protected_indices.enabled",
    "ml.model_memory_mb",
    "writer_memory_mb",
    "limits.max_body_bytes",
    "limits.max_concurrent_streams",
    "limits.max_connections",
    "thread_pool.search.size",
    "thread_pool.search.queue_size",
    "encryption.decrypt",
    "security.enabled",
    "security.password_min_length",
    "security.api_tokens.enabled",
    "security.api_tokens.max_tokens",
    "security.api_tokens.max_duration_seconds",
    "security.dashboards.multitenancy_enabled",
    "security.dashboards.private_tenant_enabled",
    "security.audit.enable_ssl",
    "security.audit.verify_hostnames",
    "security.audit.enable_ssl_client_auth",
    "security.audit.webhook.ssl.verify",
    "retention.check_interval_secs",
    "ism.job_interval_secs",
    "transport.port",
    "plugins.timeout_secs",
];

/// The config file path from `EDGEWIT_CONFIG`.
pub(super) fn config_path(env: &[(String, String)]) -> Option<String> {
    env.iter()
        .find(|(name, _)| name == CONFIG)
        .map(|(_, value)| value.clone())
}

/// Sets each `EDGEWIT_*` variable's key in `table`. Returns the variable that set each dotted key.
pub(super) fn apply(
    env: &[(String, String)],
    table: &mut Table,
) -> Result<HashMap<String, String>, ConfigError> {
    let mut sources = HashMap::new();
    apply_opensearch(env, table, &mut sources);
    apply_impersonation(env, table);
    if let Some((name, _)) = env
        .iter()
        .find(|(name, _)| name == AUTH_TOKEN || name.starts_with(AUTH_KEYS))
    {
        return Err(ConfigError(super::removed_auth(name)));
    }
    let mut vars: Vec<&(String, String)> = env
        .iter()
        .filter(|(name, _)| {
            name.starts_with(PREFIX)
                && ![CONFIG, INITIAL_ADMIN_PASSWORD].contains(&name.as_str())
                && !name.starts_with(IMPERSONATION[1])
        })
        .collect();
    vars.sort();
    for (name, raw) in vars {
        let key = KEYS
            .iter()
            .find(|key| var_name(key) == *name)
            .map(|key| (*key).to_owned())
            .or_else(|| super::forward::key(name))
            .or_else(|| super::notifications::key(name))
            .ok_or_else(|| ConfigError(format!("unknown environment variable: {name}")))?;
        if raw.is_empty() {
            return Err(ConfigError(format!("{name} is set but empty")));
        }
        set(table, &key, parse(&key, raw));
        sources.insert(key, name.clone());
    }
    Ok(sources)
}

/// Sets the keys the OpenSearch Docker image's variables name; `EDGEWIT_*` variables are applied after, so they win.
fn apply_opensearch(
    env: &[(String, String)],
    table: &mut Table,
    sources: &mut HashMap<String, String>,
) {
    let mut vars: Vec<&(String, String)> = env.iter().collect();
    vars.sort();
    for (name, raw) in vars {
        if let Some(attribute) = name.strip_prefix(NODE_ATTR).filter(|attr| !attr.is_empty()) {
            let key = format!("node.attr.{attribute}");
            set(table, &key, Value::String(raw.clone()));
            sources.insert(key, name.clone());
        } else if let Some((_, key)) = OPENSEARCH_VARS.iter().find(|(var, _)| var == name) {
            set(table, key, parse(key, raw));
            sources.insert((*key).to_owned(), name.clone());
        } else if let Some(enabled) = security_switch(name, raw) {
            set(table, "security.enabled", enabled);
            sources.insert("security.enabled".to_owned(), name.clone());
        }
    }
}

/// Sets whom users may act as. Their names may hold dots, which part the names of keys.
fn apply_impersonation(env: &[(String, String)], table: &mut Table) {
    const KEY: &str = "security.authcz.rest_impersonation_user";
    let [theirs, own] = IMPERSONATION;
    let own = env.iter().filter_map(|(name, others)| {
        let name = name.strip_prefix(own)?;
        Some((name.to_lowercase(), others))
    });
    let theirs = env.iter().filter_map(|(name, others)| {
        let name = name.strip_prefix(theirs)?;
        Some((name.to_owned(), others))
    });
    // A user of the file keeps its list unless a variable names it.
    let mut parts = KEY.split('.');
    let given = parts.try_fold(&*table, |at, part| at.get(part)?.as_table());
    let mut users = given.cloned().unwrap_or_default();
    for (name, others) in theirs.chain(own) {
        users.insert(name, list(others, ','));
    }
    if !users.is_empty() {
        set(table, KEY, Value::Table(users));
    }
}

/// The value of `security.enabled` that the OpenSearch variable `name` set to `raw` asks for: `DISABLE_SECURITY_PLUGIN`
/// turns security off only when `true`, as in the OpenSearch image; `plugins.security.disabled` is the opposite of
/// `security.enabled`, and a value that is not a boolean is passed on, so it fails with the key's error.
fn security_switch(name: &str, raw: &str) -> Option<Value> {
    match name {
        DISABLE_SECURITY_PLUGIN => (raw == "true").then_some(Value::Boolean(false)),
        SECURITY_DISABLED => Some(match raw {
            "true" => Value::Boolean(false),
            "false" => Value::Boolean(true),
            _ => Value::String(raw.to_owned()),
        }),
        _ => None,
    }
}

/// A variable's value for `key`. An env value is always text, so string and path keys take it verbatim
/// (`EDGEWIT_NODE__NAME=123` is the node "123"); only numeric and boolean keys parse it as TOML, so a wrong
/// type still fails deserialization with the key's error.
fn parse(key: &str, raw: &str) -> Value {
    if LIST_KEYS.contains(&key) || key == NAMES_KEY {
        let between = if key == NAMES_KEY { ';' } else { ',' };
        return list(raw, between);
    }
    TOML_TYPED_KEYS
        .contains(&key)
        .then(|| raw.parse().ok())
        .flatten()
        .unwrap_or_else(|| Value::String(raw.to_owned()))
}

/// The items of `raw`, parted by `between`.
fn list(raw: &str, between: char) -> Value {
    let items = raw.split(between).map(str::trim);
    let items = items.filter(|item| !item.is_empty());
    Value::Array(items.map(|item| Value::String(item.to_owned())).collect())
}

/// The variable for a dotted key: `log.level` → `EDGEWIT_LOG__LEVEL`.
fn var_name(key: &str) -> String {
    format!("{PREFIX}{}", key.replace('.', "__").to_uppercase())
}

/// Sets the dotted `key` in `table`, creating (or replacing non-table) parents.
fn set(table: &mut Table, key: &str, value: Value) {
    match key.split_once('.') {
        None => {
            table.insert(key.to_owned(), value);
        }
        Some((head, rest)) => {
            let parent = table
                .entry(head)
                .or_insert_with(|| Value::Table(Table::new()));
            if !parent.is_table() {
                *parent = Value::Table(Table::new());
            }
            if let Value::Table(parent) = parent {
                set(parent, rest, value);
            }
        }
    }
}

#[cfg(test)]
mod tests;
