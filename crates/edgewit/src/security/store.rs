//! Where the security configuration in force comes from and goes to (ADR 0032).
//!
//! - `security.source = "files"`: the YAML files in `security.config_dir`, read at every start. Nothing is stored and
//!   the REST API only reads.
//! - `security.source = "api"` (default): `<data_dir>/_security/config.json`, which the REST API changes. On the first
//!   start it is seeded from `security.config_dir`, when set, as OpenSearch seeds its security index from its files;
//!   later starts ignore the files. With `EDGEWIT_INITIAL_ADMIN_PASSWORD` set and no internal user yet, the seed adds an
//!   `admin` user with the backend role `admin`, mapped to `all_access`, as OpenSearch's demo installer does. Unlike
//!   OpenSearch's, it is not reserved: Edgewit has no admin certificate that could change a reserved user later;
//!   it does the same at a later start when every user has been deleted.
//!
//! The stored file holds bcrypt hashes, never passwords, and is written atomically ([`atomic_file`]).

use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use edgewit_core::atomic_file;
use edgewit_security::{
    SecurityConfig,
    allowlist::{self, Allowlist},
    audit::{AuditConfig, config as audit_config},
    files,
    model::{InternalUser, RoleMapping},
    nodes_dn::{self, NodesDn},
    password, statics,
    tenancy::changes::{self, Changes},
    validate,
};
use serde::Serialize;
use serde_json::{Map, Value};

use super::{
    INITIAL_ADMIN_ENV as INITIAL_ADMIN_PASSWORD,
    OPENSEARCH_INITIAL_ADMIN_ENV as OPENSEARCH_INITIAL_ADMIN_PASSWORD,
};
use crate::config::security::{Security, Source};

/// The directory in `data_dir`. Index names cannot start with `_`, so no index can take it.
pub const DIR: &str = "_security";

const FILE: &str = "config.json";

/// The stored security files under `data_dir`, which a cluster keeps the same on every node (ADR 0099): the
/// configuration, the audit configuration, the API keys, the allowlist, the nodes that may join, the changed Dashboards and sign-in settings and when sign-ins were last forgotten.
pub const SHARED: &[&str] = &[
    "_security/config.json",
    "_security/audit.json",
    "_security/api_tokens.json",
    "_security/allowlist.json",
    "_security/nodes_dn.json",
    "_security/tenancy.json",
    "_security/sign_in.json",
    "_security/forgotten.json",
];

/// When the sign-ins were last forgotten (`DELETE api/cache`, ADR 0364). Only that it changes matters.
pub const FORGOTTEN: &str = "forgotten.json";

/// The user the initial admin password creates, and its backend role.
const ADMIN: &str = "admin";

/// Where changes are saved: a directory, or nowhere when the files are the source.
#[derive(Debug, Clone)]
pub struct Store {
    dir: Option<PathBuf>,
}

impl Store {
    /// Whether the REST API may change the configuration.
    #[must_use]
    pub fn is_writable(&self) -> bool {
        self.dir.is_some()
    }

    /// Saves `config` without its built-in entries.
    ///
    /// # Errors
    ///
    /// The store is read-only, or the file cannot be written.
    pub fn save(&self, config: &SecurityConfig) -> io::Result<()> {
        self.write(FILE, &Self::config_bytes(config)?)
    }

    /// The stored form of `config`: without its built-in entries.
    ///
    /// # Errors
    ///
    /// It cannot be serialized.
    pub fn config_bytes(config: &SecurityConfig) -> io::Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&config.without_static())?)
    }

    /// Saves the audit configuration (ADR 0076).
    ///
    /// # Errors
    ///
    /// The store is read-only, or the file cannot be written.
    pub fn save_audit(&self, config: &AuditConfig) -> io::Result<()> {
        self.write(AUDIT_FILE, &serde_json::to_vec_pretty(config)?)
    }

    /// The file names [`Store::save`] and [`Store::save_audit`] write.
    pub const FILES: (&str, &str) = (FILE, AUDIT_FILE);

    /// The stored configuration, with its built-in entries, as another node of the cluster wrote it; `None` when
    /// nothing is stored here.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or holds an invalid configuration.
    pub fn stored(&self) -> Result<Option<SecurityConfig>, String> {
        let Some(bytes) = self.read(FILE)? else {
            return Ok(None);
        };
        let mut config: SecurityConfig =
            serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
        statics::add(&mut config).map_err(|err| err.to_string())?;
        validate::config(&config).map_err(|err| err.to_string())?;
        Ok(Some(config))
    }

    /// The stored audit configuration, as [`Store::stored`] reads the configuration.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or holds an invalid configuration.
    pub fn stored_audit(&self) -> Result<Option<AuditConfig>, String> {
        self.stored_as(AUDIT_FILE, audit_config::from_value)
    }

    /// The stored allowlist, as [`Store::stored`] reads the configuration.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or holds an invalid list.
    pub fn stored_allowlist(&self) -> Result<Option<Allowlist>, String> {
        self.stored_as(ALLOWLIST_FILE, allowlist::from_value)
    }

    /// The nodes that may join, as [`Store::stored`] reads the configuration.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or holds something else.
    pub fn stored_nodes_dn(&self) -> Result<Option<NodesDn>, String> {
        self.stored_as(NODES_DN_FILE, nodes_dn::from_value)
    }

    /// The changes to the Dashboards settings, as [`Store::stored`] reads the configuration.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or holds something else.
    pub fn stored_tenancy(&self) -> Result<Option<Changes>, String> {
        self.stored_as(TENANCY_FILE, changes::from_value)
    }

    /// The section `config.dynamic` of `config.yml` as the REST API changed it, as [`Store::stored`] reads the
    /// configuration.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or holds something else.
    pub fn stored_sign_in(&self) -> Result<Option<Map<String, Value>>, String> {
        self.stored_as(SIGN_IN_FILE, |value| {
            serde_json::from_value(value).map_err(|err| err.to_string())
        })
    }

    fn stored_as<T>(&self, file: &str, read: Read<T>) -> Result<Option<T>, String> {
        let Some(bytes) = self.read(file)? else {
            return Ok(None);
        };
        serde_json::from_slice(&bytes)
            .map_err(|err| err.to_string())
            .and_then(read)
            .map(Some)
    }

    fn read(&self, file: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(dir) = &self.dir else {
            return Ok(None);
        };
        match atomic_file::read(&dir.join(file)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    /// Writes `bytes` as `file` of the store.
    ///
    /// # Errors
    ///
    /// The store is read-only, or the file cannot be written.
    pub fn write(&self, file: &str, bytes: &[u8]) -> io::Result<()> {
        let Some(dir) = &self.dir else {
            return Err(io::Error::other(
                "security.source is \"files\": change the files and restart",
            ));
        };
        write_private(dir, file, bytes)
    }
}

/// Writes `file` in `dir` atomically, `dir` readable by this process's user only.
///
/// # Errors
///
/// The directory or the file cannot be written.
pub fn write_private(dir: &Path, file: &str, bytes: &[u8]) -> io::Result<()> {
    edgewit_core::atomic_file::create_dir_all(dir)?;
    // The hashes are for this process only: no other local user may read them.
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    atomic_file::write(dir, file, bytes)
}

/// The stored audit configuration (ADR 0076).
const AUDIT_FILE: &str = "audit.json";

/// The stored allowlist (ADR 0420).
pub(super) const ALLOWLIST_FILE: &str = "allowlist.json";

/// The stored nodes that may join (ADR 0474).
pub(super) const NODES_DN_FILE: &str = "nodes_dn.json";

/// The stored changes to the Dashboards settings (ADR 0421).
pub(super) const TENANCY_FILE: &str = "tenancy.json";

/// The stored changes to how users sign in (ADR 0422), with their secrets.
pub const SIGN_IN_FILE: &str = "sign_in.json";

/// The audit configuration to start with: `audit.yml`, or the one OpenSearch ships ([`start_with`]).
///
/// # Errors
///
/// A file that cannot be read or is invalid.
pub fn load_audit(security: &Security, store: &Store) -> Result<AuditConfig, String> {
    let yml = (audit_config::FILE, AuditConfig::default as fn() -> _);
    let parse = |text: &str| audit_config::parse(text).map_err(|err| err.to_string());
    let read = audit_config::from_value;
    start_with(security, store, yml, parse, (AUDIT_FILE, read))
}

/// The allowlist to start with: `allowlist.yml`, or the one OpenSearch ships ([`start_with`]).
///
/// # Errors
///
/// A file that cannot be read or is invalid.
pub fn load_allowlist(security: &Security, store: &Store) -> Result<Allowlist, String> {
    let yml = (allowlist::FILE, Allowlist::shipped as fn() -> _);
    let parse = |text: &str| allowlist::parse(text).map_err(|err| err.to_string());
    let read = allowlist::from_value;
    start_with(security, store, yml, parse, (ALLOWLIST_FILE, read))
}

/// The nodes that may join, as the REST API holds them: `nodes_dn.yml` at first ([`start_with`]). None unless
/// `security.nodes_dn_dynamic_config_enabled`.
///
/// # Errors
///
/// A file that cannot be read or is invalid.
pub fn load_nodes_dn(security: &Security, data_dir: &Path) -> Result<NodesDn, String> {
    if !(security.enabled && security.nodes_dn_dynamic_config_enabled) {
        return Ok(NodesDn::new());
    }
    let store = Store {
        dir: (security.source == Source::Api).then(|| data_dir.join(DIR)),
    };
    let yml = (nodes_dn::FILE, NodesDn::new as fn() -> _);
    let parse = |text: &str| nodes_dn::parse(text).map_err(|err| err.to_string());
    let read = nodes_dn::from_value;
    start_with(security, &store, yml, parse, (NODES_DN_FILE, read))
}

/// How a stored file is read.
type Read<T> = fn(Value) -> Result<T, String>;

/// A configuration with a file of its own to start with. With `source = "files"` it is `yml` in `security.config_dir`; with
/// `source = "api"` the stored one, seeded on its first start from `yml` as the other files are. Without a file it is what
/// comes with the name of `yml`.
fn start_with<T: Serialize>(
    security: &Security,
    store: &Store,
    (yml, without): (&str, fn() -> T),
    parse: impl Fn(&str) -> Result<T, String>,
    (file, read): (&str, Read<T>),
) -> Result<T, String> {
    let from_files = || -> Result<T, String> {
        let Some(path) = security.config_dir.as_ref().map(|dir| dir.join(yml)) else {
            return Ok(without());
        };
        match fs::read_to_string(&path) {
            Ok(text) => parse(&text),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(without()),
            Err(err) => Err(format!("cannot read {}: {err}", path.display())),
        }
    };
    let Some(dir) = &store.dir else {
        return from_files();
    };
    let stored = dir.join(file);
    match atomic_file::read(&stored) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
            .map_err(|err| err.to_string())
            .and_then(read)
            .map_err(|err| format!("cannot parse {}: {err}", stored.display())),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let config = from_files()?;
            serde_json::to_vec_pretty(&config)
                .map_err(io::Error::from)
                .and_then(|bytes| store.write(file, &bytes))
                .map_err(|err| format!("cannot write {}: {err}", stored.display()))?;
            Ok(config)
        }
        Err(err) => Err(format!("cannot read {}: {err}", stored.display())),
    }
}

/// The configuration to start with, and where it is saved.
///
/// # Errors
///
/// A file that cannot be read or is invalid, a weak initial admin password, or a configuration without any user.
pub fn load(
    security: &Security,
    data_dir: &Path,
    initial_admin: Option<&str>,
) -> Result<(SecurityConfig, Store), String> {
    if security.source == Source::Files {
        let dir = security.config_dir.as_deref().unwrap_or(Path::new("."));
        let config = files::read_dir(dir).map_err(|err| err.to_string())?;
        return Ok((usable(config)?, Store { dir: None }));
    }
    let store = Store {
        dir: Some(data_dir.join(DIR)),
    };
    let stored = data_dir.join(DIR).join(FILE);
    let config = match atomic_file::read(&stored) {
        Ok(bytes) => {
            let mut config: SecurityConfig = serde_json::from_slice(&bytes)
                .map_err(|err| format!("cannot parse {}: {err}", stored.display()))?;
            statics::add(&mut config).map_err(|err| err.to_string())?;
            validate::config(&config).map_err(|err| err.to_string())?;
            // Every user deleted: the initial admin password is the way back in.
            if let Some(password) = initial_admin.filter(|_| config.internal_users.is_empty()) {
                add_admin(&mut config, security, password)?;
                store
                    .save(&config)
                    .map_err(|err| format!("cannot write {}: {err}", stored.display()))?;
            }
            config
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let config = seed(security, initial_admin)?;
            store
                .save(&config)
                .map_err(|err| format!("cannot write {}: {err}", stored.display()))?;
            config
        }
        Err(err) => return Err(format!("cannot read {}: {err}", stored.display())),
    };
    Ok((usable(config)?, store))
}

/// The first configuration: the files, if any, and the initial admin.
fn seed(security: &Security, initial_admin: Option<&str>) -> Result<SecurityConfig, String> {
    let mut config = if let Some(dir) = &security.config_dir {
        files::read_dir(dir).map_err(|err| err.to_string())?
    } else {
        let mut config = SecurityConfig::default();
        statics::add(&mut config).map_err(|err| err.to_string())?;
        config
    };
    if let Some(password) = initial_admin.filter(|_| config.internal_users.is_empty()) {
        add_admin(&mut config, security, password)?;
    }
    Ok(config)
}

fn add_admin(
    config: &mut SecurityConfig,
    security: &Security,
    initial: &str,
) -> Result<(), String> {
    security
        .policy()?
        .check(ADMIN, initial)
        .map_err(|refusal| {
            format!("{INITIAL_ADMIN_PASSWORD} (or {OPENSEARCH_INITIAL_ADMIN_PASSWORD}) is refused: {refusal}")
        })?;
    config.internal_users.insert(
        ADMIN.to_owned(),
        InternalUser {
            hash: password::hash(initial)?,
            backend_roles: vec![ADMIN.to_owned()],
            description: Some("Admin user, created from the initial admin password".to_owned()),
            ..InternalUser::default()
        },
    );
    let mapping = config
        .roles_mapping
        .entry("all_access".to_owned())
        .or_insert_with(|| RoleMapping {
            description: Some("Maps admin to all_access".to_owned()),
            ..RoleMapping::default()
        });
    if !mapping.backend_roles.iter().any(|role| role == ADMIN) {
        mapping.backend_roles.push(ADMIN.to_owned());
    }
    Ok(())
}

/// A configuration nobody can sign in to would lock everyone out: refuse it.
fn usable(config: SecurityConfig) -> Result<SecurityConfig, String> {
    if config.internal_users.is_empty() {
        return Err(format!(
            "security.enabled is true but there is no internal user: add internal_users.yml to security.config_dir, or set {OPENSEARCH_INITIAL_ADMIN_PASSWORD} for the first start"
        ));
    }
    Ok(config)
}

#[cfg(test)]
mod tests;
