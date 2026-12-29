//! Reading the security plugin's YAML files: `internal_users.yml`, `roles.yml`, `roles_mapping.yml` and
//! `action_groups.yml` from one directory, as `securityadmin.sh` reads OpenSearch's `config/opensearch-security`.
//! Each file starts with `_meta: {type, config_version: 2}`. A missing file is an empty one.

use std::{collections::BTreeMap, fmt, fs, io, path::Path};

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{
    model::{Kind, SecurityConfig},
    statics,
};

/// Why a configuration cannot be used. The message names the file and the entry, never a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError(pub String);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

/// Reads the four files in `dir`, adds the built-in roles and action groups, and checks the result
/// ([`crate::validate::config`]).
///
/// # Errors
///
/// A file that cannot be read or parsed, a wrong `_meta`, an unknown field, or what validation refuses.
pub fn read_dir(dir: &Path) -> Result<SecurityConfig, LoadError> {
    let mut config = SecurityConfig {
        internal_users: read(dir, Kind::InternalUsers)?,
        roles: read(dir, Kind::Roles)?,
        roles_mapping: read(dir, Kind::RolesMapping)?,
        action_groups: read(dir, Kind::ActionGroups)?,
        tenants: read(dir, Kind::Tenants)?,
    };
    statics::add(&mut config)?;
    crate::validate::config(&config)?;
    Ok(config)
}

fn read<T: DeserializeOwned + Default>(
    dir: &Path,
    kind: Kind,
) -> Result<BTreeMap<String, T>, LoadError> {
    let path = dir.join(kind.file_name());
    match fs::read_to_string(&path) {
        Ok(text) => parse(kind, &text),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(err) => Err(LoadError(format!("cannot read {}: {err}", path.display()))),
    }
}

/// Parses one file's text: `_meta` and then one entry per key. An entry with no fields (`name:` alone) takes every
/// default; a file with nothing but comments has no entries.
///
/// # Errors
///
/// Text that is not YAML, a missing or wrong `_meta`, or an entry with an unknown or mistyped field.
pub fn parse<T: DeserializeOwned + Default>(
    kind: Kind,
    text: &str,
) -> Result<BTreeMap<String, T>, LoadError> {
    entries(
        kind.file_name(),
        kind.meta_type(),
        kind.resource_name(),
        text,
    )
}

/// [`parse`] for the file `file` of `meta_type`, whose entries messages call `resource`.
pub(crate) fn entries<T: DeserializeOwned + Default>(
    file: &str,
    meta_type: &str,
    resource: &str,
    text: &str,
) -> Result<BTreeMap<String, T>, LoadError> {
    if is_blank(text) {
        return Ok(BTreeMap::new());
    }
    let mut entries: BTreeMap<String, Value> =
        serde_saphyr::from_str::<Option<BTreeMap<String, Value>>>(text)
            .map_err(|err| LoadError(format!("{file} is not valid YAML: {err}")))?
            .unwrap_or_default();
    check_meta(file, meta_type, entries.remove("_meta"))?;
    entries
        .into_iter()
        .map(|(name, value)| {
            let entry = if value.is_null() {
                T::default()
            } else {
                serde_json::from_value(value)
                    .map_err(|err| LoadError(format!("{file}: {resource} [{name}]: {err}")))?
            };
            Ok((name, entry))
        })
        .collect()
}

/// Whether `text` holds nothing but blank lines, comments and document markers.
fn is_blank(text: &str) -> bool {
    text.lines()
        .map(str::trim)
        .all(|line| line.is_empty() || line.starts_with('#') || line == "---" || line == "...")
}

/// `config` of the file `file` with the text `text`, which has nothing else but `_meta`; `null` without one.
pub(crate) fn single(file: &str, meta_type: &str, text: &str) -> Result<Value, LoadError> {
    let mut sections: BTreeMap<String, Value> = serde_saphyr::from_str::<Option<_>>(text)
        .map_err(|err| LoadError(format!("{file} is not valid YAML: {err}")))?
        .unwrap_or_default();
    check_meta(file, meta_type, sections.remove("_meta"))?;
    let config = sections.remove("config").unwrap_or(Value::Null);
    match sections.keys().next() {
        Some(other) => Err(LoadError(format!(
            "{file}: unknown field [{other}], expected _meta and config"
        ))),
        None => Ok(config),
    }
}

/// `_meta` of `file` must be `{type: <meta_type>, config_version: 2}`: the format of OpenSearch 1.0 and later.
pub(crate) fn check_meta(
    file: &str,
    meta_type: &str,
    meta: Option<Value>,
) -> Result<(), LoadError> {
    let Some(meta) = meta else {
        return Err(LoadError(format!(
            "{file} has no _meta: start it with _meta: {{type: \"{meta_type}\", config_version: 2}}"
        )));
    };
    let found = meta.get("type").and_then(Value::as_str);
    if found != Some(meta_type) {
        return Err(LoadError(format!(
            "{file}: _meta.type is {}, expected \"{meta_type}\"",
            found.map_or_else(|| "missing".to_owned(), |found| format!("\"{found}\""))
        )));
    }
    match meta.get("config_version").and_then(Value::as_u64) {
        Some(2) => Ok(()),
        _ => Err(LoadError(format!(
            "{file}: _meta.config_version must be 2 (the format of OpenSearch 1.0 and later)"
        ))),
    }
}

#[cfg(test)]
mod tests;
