//! Configuration (spec §6, ADR 0003): defaults < TOML file < `EDGEWIT_*` environment variables, fail fast.

pub mod audit;
pub mod cluster;
mod env;
pub mod forward;
pub mod notifications;
pub mod plugins;
pub mod pressure;
pub mod reindex;
pub mod remote_store;
pub mod security;
#[cfg(test)]
mod tests;
pub mod thread_pool;

use std::{collections::HashMap, fmt, net::SocketAddr, path::PathBuf};

use serde::Deserialize;
use toml::{Table, Value};

/// Every spec §6 key, dotted. The environment may set only these.
const KEYS: &[&str] = &[
    "bind",
    "data_dir",
    "index_definitions_dir",
    "writer_memory_mb",
    "encryption.key_file",
    "encryption.old_key_file",
    "encryption.repository_key_file",
    "encryption.repository_read_key_file",
    "encryption.decrypt",
    "limits.max_body_bytes",
    "limits.max_concurrent_streams",
    "limits.max_connections",
    "indexing_pressure.memory.limit",
    "thread_pool.search.size",
    "thread_pool.search.queue_size",
    "log.level",
    "tls.cert_file",
    "tls.key_file",
    "retention.check_interval_secs",
    "ism.job_interval_secs",
    "cluster.name",
    "cluster.initial_cluster_manager_nodes",
    "node.name",
    "node.roles",
    "node.search.cache.size",
    "discovery.type",
    "discovery.seed_hosts",
    "transport.port",
    "transport.host",
    "transport.publish_host",
    "transport.tls.cert_file",
    "transport.tls.key_file",
    "transport.tls.ca_file",
    "path.repo",
    "ingest.geoip.database_path",
    "notifications.ca_file",
    "notifications.host_deny_list",
    "reindex.remote.allowlist",
    "reindex.ssl.certificate_authorities",
    "security.enabled",
    "security.config_dir",
    "security.source",
    "security.password_min_length",
    "security.password_strength",
    "security.restapi_roles_enabled",
    "security.audit.type",
    "security.audit.index",
    "security.audit.http_endpoints",
    "security.audit.enable_ssl",
    "security.audit.verify_hostnames",
    "security.audit.enable_ssl_client_auth",
    "security.audit.pemtrustedcas_filepath",
    "security.audit.pemcert_filepath",
    "security.audit.pemkey_filepath",
    "security.audit.username",
    "security.audit.password",
    "security.audit.webhook.url",
    "security.audit.webhook.format",
    "security.audit.webhook.ssl.verify",
    "security.audit.webhook.ssl.pemtrustedcas_filepath",
    "security.compliance.salt",
    "security.masked_fields.algorithm",
    "security.api_tokens.enabled",
    "security.api_tokens.max_tokens",
    "security.api_tokens.max_duration_seconds",
    "security.dashboards.multitenancy_enabled",
    "security.dashboards.private_tenant_enabled",
    "security.dashboards.default_tenant",
    "security.dashboards.index",
    "security.dashboards.server_username",
    "plugins.sidecars",
    "plugins.timeout_secs",
];

/// The keys whose value is never echoed.
const SECRET_KEYS: &[&str] = &[
    "security.audit.password",
    "security.audit.webhook.url",
    "security.compliance.salt",
];

/// tantivy's minimum writer memory budget.
const MIN_WRITER_MEMORY_MB: u64 = 15;

/// The validated configuration.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_bind")]
    pub bind: SocketAddr,
    pub data_dir: PathBuf,
    pub index_definitions_dir: Option<PathBuf>,
    #[serde(default = "default_writer_memory_mb")]
    pub writer_memory_mb: u64,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub encryption: crate::encryption::Encryption,
    #[serde(default)]
    pub indexing_pressure: pressure::IndexingPressure,
    #[serde(default)]
    pub thread_pool: thread_pool::ThreadPool,
    #[serde(default)]
    pub log: Log,
    #[serde(default)]
    pub tls: Tls,
    #[serde(default)]
    pub retention: Retention,
    #[serde(default)]
    pub ism: Ism,
    #[serde(default)]
    pub cluster: cluster::Cluster,
    #[serde(default)]
    pub node: cluster::Node,
    #[serde(default)]
    pub discovery: cluster::Discovery,
    #[serde(default)]
    pub transport: cluster::Transport,
    #[serde(default)]
    pub path: Paths,
    #[serde(default)]
    pub ingest: Ingest,
    #[serde(default)]
    pub security: security::Security,
    #[serde(default)]
    pub plugins: plugins::Plugins,
    #[serde(default)]
    pub forward: forward::Forward,
    #[serde(default)]
    pub notifications: notifications::Notifications,
    #[serde(default)]
    pub reindex: reindex::Reindex,
    /// What the audit event of this configuration shows, secrets hidden (ADR 0076).
    #[serde(skip)]
    pub audited: serde_json::Value,
}

/// `path.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Paths {
    /// `path.repo`: the directories snapshot repositories may live in (ADR 0025). None by default, so no
    /// repository can be registered until it is set, as in OpenSearch.
    pub repo: Vec<PathBuf>,
}

/// `ingest.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ingest {
    pub geoip: GeoIp,
}

/// `ingest.geoip.*` (ADR 0154).
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GeoIp {
    /// The directory of the `geoip` processor's databases; `ingest-geoip` in the data directory by default.
    pub database_path: Option<PathBuf>,
}

/// `ism.*` (ADR 0016).
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ism {
    /// How often managed indices take their next policy step, in seconds; OpenSearch's `job_interval` is 5 minutes.
    pub job_interval_secs: u64,
}

impl Default for Ism {
    fn default() -> Self {
        Self {
            job_interval_secs: 300,
        }
    }
}

/// `retention.*` (ADR 0012).
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Retention {
    /// How often indices with `index.data.retention` are swept, in seconds.
    pub check_interval_secs: u64,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            check_interval_secs: 3600,
        }
    }
}

/// `limits.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    pub max_body_bytes: u64,
    pub max_concurrent_streams: u32,
    pub max_connections: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_body_bytes: 104_857_600,
            max_concurrent_streams: 100,
            max_connections: 1024,
        }
    }
}

/// `log.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Log {
    pub level: Level,
}

/// `log.level`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}

/// `tls.*` (ADR 0021): HTTPS from a PEM certificate chain and its private key. Both or neither.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tls {
    pub cert_file: Option<PathBuf>,
    pub key_file: Option<PathBuf>,
}

impl Tls {
    /// The certificate and key files, when HTTPS is on.
    #[must_use]
    pub fn files(&self) -> Option<(&std::path::Path, &std::path::Path)> {
        Some((self.cert_file.as_deref()?, self.key_file.as_deref()?))
    }
}

fn default_bind() -> SocketAddr {
    SocketAddr::from(([0, 0, 0, 0], 9200))
}

fn default_writer_memory_mb() -> u64 {
    50
}

/// Why the configuration was rejected. Its `Display` is the message printed on stderr.
#[derive(Debug)]
pub struct ConfigError(String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

/// Loads the configuration from the CLI `args` (without the program name) and the environment `env`.
///
/// # Errors
///
/// A bad argument, an unreadable or invalid config file, an unknown key or `EDGEWIT_*` variable, an invalid value,
/// or a missing `data_dir`.
pub fn load(
    args: impl IntoIterator<Item = String>,
    env: impl IntoIterator<Item = (String, String)>,
) -> Result<Config, ConfigError> {
    let env: Vec<(String, String)> = env.into_iter().collect();
    let path = config_path(args)?.or_else(|| env::config_path(&env));
    let mut table = match path {
        Some(path) => read_file(&path)?,
        None => Table::new(),
    };
    if table.contains_key("auth") {
        return Err(ConfigError(removed_auth("auth")));
    }
    let sources = env::apply(&env, &mut table)?;
    let mut config = parse(&table, &sources, &env)?;
    if config.data_dir.as_os_str().is_empty() {
        return Err(invalid(&table, &sources, "data_dir", "must not be empty"));
    }
    if config.writer_memory_mb < MIN_WRITER_MEMORY_MB {
        return Err(invalid(
            &table,
            &sources,
            "writer_memory_mb",
            format!("must be at least {MIN_WRITER_MEMORY_MB}"),
        ));
    }
    for (key, value) in [
        (
            "retention.check_interval_secs",
            config.retention.check_interval_secs,
        ),
        ("ism.job_interval_secs", config.ism.job_interval_secs),
        ("plugins.timeout_secs", config.plugins.timeout_secs),
    ] {
        if value == 0 {
            return Err(invalid(&table, &sources, key, "must be at least 1"));
        }
    }
    let alone = match (&config.tls.cert_file, &config.tls.key_file) {
        (Some(_), None) => Some(("tls.key_file", "is needed with tls.cert_file")),
        (None, Some(_)) => Some(("tls.cert_file", "is needed with tls.key_file")),
        _ => None,
    };
    if let Some((key, reason)) = alone {
        return Err(invalid(&table, &sources, key, reason));
    }
    if let Err(reason) = config.plugins.parsed() {
        // Never echoed: a sidecar URL could hold credentials put there by mistake.
        let source = sources
            .get("plugins.sidecars")
            .map_or_else(String::new, |var| format!(" (from {var})"));
        return Err(ConfigError(format!(
            "invalid config: plugins.sidecars{source}: {reason}"
        )));
    }
    if let Some((key, reason)) = config.forward.check(&config.data_dir) {
        return Err(invalid(&table, &sources, &key, reason));
    }
    if let Some((key, reason)) = config.notifications.check(&config.data_dir) {
        return Err(invalid(&table, &sources, &key, reason));
    }
    if let Some((key, reason)) = config.reindex.check() {
        return Err(invalid(&table, &sources, key, reason));
    }
    config.discovery.settle(&config.cluster);
    if config.discovery.is_cluster() && config.index_definitions_dir.is_some() {
        return Err(invalid(
            &table,
            &sources,
            "index_definitions_dir",
            "is not supported in a cluster yet: create the indices through the API",
        ));
    }
    if let Some((key, reason)) = cluster::check(&config.cluster, &config.node, &config.discovery)
        .or_else(|| crate::searchable::check(&config.node))
        .or_else(|| config.transport.tls.check())
        .or_else(|| {
            security::check(
                &config.security,
                config.discovery.is_cluster(),
                config.transport.tls.files().is_some(),
            )
        })
        .or_else(|| audit::check(&config.security.audit))
        .or_else(|| config.indexing_pressure.check())
        .or_else(|| config.thread_pool.check())
        .or_else(|| config.encryption.check())
    {
        return Err(invalid(&table, &sources, key, reason));
    }
    remote_store::read(&config.node.attr)
        .map_err(|err| ConfigError(format!("invalid config: {err}")))?;
    Ok(config)
}

/// The configuration in `table`, read from the file and `env`, not validated yet; `sources` names the variable of a key.
fn parse(
    table: &Table,
    sources: &HashMap<String, String>,
    env: &[(String, String)],
) -> Result<Config, ConfigError> {
    // `toml::de::Error` keeps the key path private (only in its `Display`); `serde_path_to_error` exposes it so the
    // error can name the env var and value. Already in the tree through axum, so it adds no crate.
    let mut config: Config = serde_path_to_error::deserialize(Value::Table(table.clone()))
        .map_err(|err| {
            let key = err.path().to_string();
            invalid(table, sources, &key, err.inner())
        })?;
    config.audited = edgewit_security::audit::external::body(
        &serde_json::to_value(table).unwrap_or_default(),
        env,
    );
    Ok(config)
}

/// The error for `what`, a setting of the token auth that Edgewit 3.0 removed (ADR 0038).
fn removed_auth(what: &str) -> String {
    format!(
        "{what} is no longer supported: Edgewit 3.0 removed the token (auth.*); use security.enabled with internal \
         users, as in OpenSearch (OPENSEARCH_INITIAL_ADMIN_PASSWORD creates the user admin), or \
         DISABLE_SECURITY_PLUGIN=true. See Upgrading to 3.0"
    )
}

/// The `--config` path, if given. Any other argument is an error.
fn config_path(args: impl IntoIterator<Item = String>) -> Result<Option<String>, ConfigError> {
    let mut args = args.into_iter();
    let mut path = None;
    while let Some(arg) = args.next() {
        if arg != "--config" {
            return Err(ConfigError(format!("unknown argument: {arg}")));
        }
        let value = args
            .next()
            .ok_or_else(|| ConfigError("--config needs a path".to_owned()))?;
        path = Some(value);
    }
    Ok(path)
}

fn read_file(path: &str) -> Result<Table, ConfigError> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| ConfigError(format!("cannot read config file {path}: {err}")))?;
    // The parser's `Display` quotes the offending source line, which may hold a secret put in the file by mistake.
    text.parse().map_err(|err: toml::de::Error| {
        let (line, column) = err
            .span()
            .map_or((0, 0), |span| line_column(&text, span.start));
        ConfigError(format!(
            "cannot parse config file {path}: line {line}, column {column}: {}",
            err.message()
        ))
    })
}

/// The 1-based line and column of the byte `offset` in `text`.
fn line_column(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    (
        before.matches('\n').count() + 1,
        before[line_start..].chars().count() + 1,
    )
}

/// An error naming the dotted `key`, the env var that set it (if any) and, for a spec §6 key, the rejected value.
/// An unknown key's value is never echoed: it is most likely a secret put in the config by mistake (issue #25).
fn invalid(
    table: &Table,
    sources: &HashMap<String, String>,
    key: &str,
    reason: impl fmt::Display,
) -> ConfigError {
    if key == "." {
        return ConfigError(format!("invalid config: {reason}"));
    }
    let source = sources
        .get(key)
        .map_or_else(String::new, |var| format!(" (from {var})"));
    let value = lookup(table, key)
        // A password and a webhook URL (a Slack URL holds its token) are secrets.
        .filter(|_| KEYS.contains(&key) && !SECRET_KEYS.contains(&key))
        .map_or_else(String::new, |value| format!(" = {value}"));
    ConfigError(format!("invalid config: {key}{source}{value}: {reason}"))
}

/// The value at the dotted `key` in `table`.
fn lookup<'a>(table: &'a Table, key: &str) -> Option<&'a Value> {
    let (head, rest) = key.split_once('.').unwrap_or((key, ""));
    let value = table.get(head)?;
    if rest.is_empty() {
        Some(value)
    } else {
        lookup(value.as_table()?, rest)
    }
}
