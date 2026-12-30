//! Index definition files (spec §6, ADR 0010): each `{name}.json` in `index_definitions_dir` is a create-index body.
//! At startup a missing index is created, an existing one gets the file's added fields, and any other mapping change
//! stops the server. Defined indices cannot be deleted through the API (Q9).

use std::{
    fmt, fs,
    path::{Path, PathBuf},
};

use crate::{
    catalog::{Catalog, IndexMeta},
    create_body::CreateBody,
    error::IndexError,
    mapping::MappingUpdate,
};

/// One parsed definition file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    /// The index name: the file name without `.json`.
    pub name: String,
    pub path: PathBuf,
    pub body: CreateBody,
}

/// What [`apply`] did to one index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Created,
    /// Fields were added, or `dynamic` changed.
    Updated,
    Unchanged,
}

/// The result of [`apply`] for one definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub name: String,
    pub outcome: Outcome,
    /// The file's settings differ from the existing index's. Settings are applied only when the index is created.
    pub settings_ignored: bool,
}

/// Why the definitions could not be read or applied. Its `Display` names the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionError(String);

impl DefinitionError {
    fn at(path: &Path, reason: impl fmt::Display) -> Self {
        Self(format!("index definition {}: {reason}", path.display()))
    }
}

impl fmt::Display for DefinitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DefinitionError {}

/// Reads every `*.json` file in `dir`, sorted by name. Other files are skipped.
///
/// # Errors
///
/// An unreadable directory or file, a file name that is not a valid index name, or a body `PUT /{index}` would
/// refuse.
pub fn read_dir(dir: &Path) -> Result<Vec<Definition>, DefinitionError> {
    let entries = fs::read_dir(dir).map_err(|err| DefinitionError::at(dir, err))?;
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry.map_err(|err| DefinitionError::at(dir, err))?.path();
        if path.extension().is_some_and(|ext| ext == "json") && path.is_file() {
            paths.push(path);
        }
    }
    paths.sort();
    paths.into_iter().map(|path| read_file(&path)).collect()
}

fn read_file(path: &Path) -> Result<Definition, DefinitionError> {
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| DefinitionError::at(path, "the file name is not valid UTF-8"))?
        .to_owned();
    crate::name::validate(&name).map_err(|err| DefinitionError::at(path, err.reason))?;
    let bytes = fs::read(path).map_err(|err| DefinitionError::at(path, err))?;
    let body = CreateBody::read(&bytes).map_err(|err| DefinitionError::at(path, err.reason))?;
    Ok(Definition {
        name,
        path: path.to_owned(),
        body,
    })
}

/// Applies `definitions` to `catalog` in order, then protects their indices from deletion. Stops at the first error;
/// the definitions before it stay applied, as each one is its own catalog commit.
///
/// # Errors
///
/// A mapping change the `PUT /{index}/_mapping` rules refuse (a changed type or date format, more fields than
/// `index.mapping.total_fields.limit`), or a failed commit.
pub fn apply(
    catalog: &Catalog,
    definitions: &[Definition],
) -> Result<Vec<Applied>, DefinitionError> {
    let applied = definitions
        .iter()
        .map(|definition| {
            apply_one(catalog, definition)
                .map_err(|err| DefinitionError::at(&definition.path, err.reason))
        })
        .collect::<Result<Vec<_>, _>>()?;
    catalog.protect(definitions.iter().map(|definition| definition.name.clone()));
    Ok(applied)
}

fn apply_one(catalog: &Catalog, definition: &Definition) -> Result<Applied, IndexError> {
    let CreateBody {
        settings,
        mappings,
        aliases,
    } = &definition.body;
    let name = definition.name.clone();
    let Some(existing) = catalog.get(&name) else {
        mappings.check_limits(&settings.limits)?;
        catalog.create(IndexMeta {
            settings: settings.clone(),
            mappings: mappings.clone(),
            aliases: aliases.clone(),
            ..IndexMeta::new(&name).map_err(IndexError::from)?
        })?;
        return Ok(Applied {
            name,
            outcome: Outcome::Created,
            settings_ignored: false,
        });
    };
    let update = MappingUpdate {
        dynamic: mappings.dynamic_set.then_some(mappings.dynamic),
        properties: mappings.properties.clone(),
        derived: mappings.derived.clone(),
        meta: mappings.meta.clone(),
        options: mappings.options.clone(),
        detection: mappings.detection.clone(),
        routing_required: Some(mappings.routing_required),
        source: (!mappings.source.is_whole()).then(|| mappings.source.clone()),
    };
    let mut merged = existing.mappings.clone();
    merged.check_nesting(&update)?;
    merged.merge(&update)?;
    let outcome = if merged == existing.mappings {
        Outcome::Unchanged
    } else {
        catalog.update(std::slice::from_ref(&name), |meta| {
            meta.merge_mappings(&update)
        })?;
        Outcome::Updated
    };
    Ok(Applied {
        settings_ignored: existing.settings != *settings,
        name,
        outcome,
    })
}

#[cfg(test)]
mod tests;
