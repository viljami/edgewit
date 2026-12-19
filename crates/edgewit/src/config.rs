//! Configuration (spec §6, ADR 0003): defaults < TOML file < `EDGEWIT_*` environment variables, fail fast.

pub mod cluster;
mod env;
pub mod security;
#[cfg(test)]
mod tests;

use std::{collections::HashMap, fmt, net::SocketAddr, path::PathBuf};

use serde::Deserialize;
use toml::{Table, Value};

/// Every spec §6 key, dotted. The environment may set only these.
const KEYS: &[&str] = &[
    "bind",
    "data_dir",
    "index_definitions_dir",
    "writer_memory_mb",
    "limits.max_body_bytes",
    "limits.max_concurrent_streams",
    "limits.max_connections",
    "log.level",
    "auth.enabled",
    "auth.token_file",
    "auth.basic_username",
    "tls.cert_file",
    "tls.key_file",
    "retention.check_interval_secs",
    "ism.job_interval_secs",
    "cluster.name",
    "cluster.initial_cluster_manager_nodes",
    "node.name",
    "node.roles",
    "discovery.type",
    "discovery.seed_hosts",
    "transport.port",
    "transport.host",
    "transport.publish_host",
    "transport.tls.cert_file",
    "transport.tls.key_file",
    "transport.tls.ca_file",
    "path.repo",
    "security.enabled",
    "security.config_dir",
    "security.source",
    "security.password_min_length",
    "security.password_strength",
    "security.restapi_roles_enabled",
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
    pub log: Log,
    #[serde(default)]
    pub auth: Auth,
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
    pub security: security::Security,
    /// Whether the file or the environment set `security.enabled`, rather than leaving it to the default.
    #[serde(skip)]
    pub security_chosen: bool,
}

impl Config {
    /// Warnings about settings that Edgewit 3.0 changes, so a node can be moved before the upgrade: 3.0 turns
    /// security on by default, as OpenSearch does, and removes the token (`auth.*`).
    #[must_use]
    pub fn upgrade_warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        if self.auth.enabled {
            warnings.push(
                "auth.* (the API token) is removed in Edgewit 3.0: move to security.enabled = true with internal \
                 users; OPENSEARCH_INITIAL_ADMIN_PASSWORD creates the user admin on the first start"
                    .to_owned(),
            );
        } else if !self.security_chosen {
            warnings.push(
                "security is off by default until Edgewit 3.0, which turns it on as OpenSearch does: set \
                 OPENSEARCH_INITIAL_ADMIN_PASSWORD to start with the user admin, or DISABLE_SECURITY_PLUGIN=true \
                 (security.enabled = false) to keep it off"
                    .to_owned(),
            );
        }
        warnings
    }
}

/// `path.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Paths {
    /// `path.repo`: the directories snapshot repositories may live in (ADR 0025). None by default, so no
    /// repository can be registered until it is set, as in OpenSearch.
    pub repo: Vec<PathBuf>,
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

/// `auth.*`. The token itself is never part of the config (spec §6).
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Auth {
    pub enabled: bool,
    pub token_file: Option<PathBuf>,
    pub basic_username: String,
}

impl Default for Auth {
    fn default() -> Self {
        Self {
            enabled: false,
            token_file: None,
            basic_username: "edgewit".to_owned(),
        }
    }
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
    let sources = env::apply(&env, &mut table)?;
    // `toml::de::Error` keeps the key path private (only in its `Display`); `serde_path_to_error` exposes it so the
    // error can name the env var and value. Already in the tree through axum, so it adds no crate.
    let mut config: Config = serde_path_to_error::deserialize(Value::Table(table.clone()))
        .map_err(|err| {
            let key = err.path().to_string();
            invalid(&table, &sources, &key, err.inner())
        })?;
    config.security_chosen = lookup(&table, "security.enabled").is_some();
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
    ] {
        if value == 0 {
            return Err(invalid(&table, &sources, key, "must be at least 1"));
        }
    }
    match (&config.tls.cert_file, &config.tls.key_file) {
        (Some(_), None) => {
            return Err(invalid(
                &table,
                &sources,
                "tls.key_file",
                "is needed with tls.cert_file",
            ));
        }
        (None, Some(_)) => {
            return Err(invalid(
                &table,
                &sources,
                "tls.cert_file",
                "is needed with tls.key_file",
            ));
        }
        _ => {}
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
        .or_else(|| config.transport.tls.check())
        .or_else(|| {
            security::check(
                &config.security,
                config.auth.enabled,
                config.discovery.is_cluster(),
                config.transport.tls.files().is_some(),
            )
        })
    {
        return Err(invalid(&table, &sources, key, reason));
    }
    Ok(config)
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
        .filter(|_| KEYS.contains(&key))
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
