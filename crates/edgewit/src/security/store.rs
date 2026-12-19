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
    SecurityConfig, files,
    model::{InternalUser, RoleMapping},
    password, statics, validate,
};

use super::{
    INITIAL_ADMIN_ENV as INITIAL_ADMIN_PASSWORD,
    OPENSEARCH_INITIAL_ADMIN_ENV as OPENSEARCH_INITIAL_ADMIN_PASSWORD,
};
use crate::config::security::{Security, Source};

/// The directory in `data_dir`. Index names cannot start with `_`, so no index can take it.
pub const DIR: &str = "_security";

const FILE: &str = "config.json";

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
        let Some(dir) = &self.dir else {
            return Err(io::Error::other(
                "security.source is \"files\": change the files and restart",
            ));
        };
        fs::create_dir_all(dir)?;
        // The hashes are for this process only: no other local user may read them.
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        let bytes = serde_json::to_vec_pretty(&config.without_static())?;
        atomic_file::write(dir, FILE, &bytes)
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
    let config = match fs::read(&stored) {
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
        .policy()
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
