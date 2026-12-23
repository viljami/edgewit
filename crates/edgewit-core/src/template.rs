//! Composable index templates (T-149): `PUT|GET|HEAD|DELETE /_index_template/{name}`. When an index is created, the
//! matching template with the highest priority gives it settings, mappings and aliases, and the create body's own
//! win. Templates are kept in `<data_dir>/templates.json`, replaced atomically (ADR 0005).
//! <https://docs.opensearch.org/3.10/im-plugin/index-templates/>

pub mod body;
pub mod component;
mod data_stream;
pub mod hidden;

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use self::body::{merge, parse};
use crate::{
    atomic_file,
    catalog::glob_matches,
    error::{ErrorKind, IndexError},
};

const FILE: &str = "templates.json";

/// Where component templates are kept, next to `templates.json`.
pub const COMPONENT_FILE: &str = "component_templates.json";

/// One template as stored: the body's parts, normalized.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexTemplate {
    pub index_patterns: Vec<String>,
    /// `template.settings` as flat `index.`-prefixed keys with string values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mappings: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    /// The component templates whose settings, mappings and aliases go under this one's, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub composed_of: Vec<String>,
    /// The timestamp field of the data streams this template makes (ADR 0130); `None` makes indices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_stream: Option<String>,
}

impl IndexTemplate {
    /// The template as `GET /_index_template` shows it.
    #[must_use]
    pub fn render(&self) -> Value {
        let mut template = Map::new();
        if let Some(settings) = &self.settings {
            template.insert("settings".into(), body::nest(settings));
        }
        if let Some(mappings) = &self.mappings {
            template.insert("mappings".into(), mappings.clone());
        }
        if let Some(aliases) = &self.aliases {
            template.insert("aliases".into(), Value::Object(aliases.clone()));
        }
        let mut out = Map::new();
        out.insert("index_patterns".into(), json!(self.index_patterns));
        // OpenSearch 3.10.1 shows `composed_of` only next to a `template`, or when it names templates.
        let has_template = !template.is_empty();
        if has_template {
            out.insert("template".into(), Value::Object(template));
        }
        if has_template || !self.composed_of.is_empty() {
            out.insert("composed_of".into(), json!(self.composed_of));
        }
        if let Some(priority) = self.priority {
            out.insert("priority".into(), priority.into());
        }
        if let Some(version) = self.version {
            out.insert("version".into(), version.into());
        }
        if let Some(meta) = &self.meta {
            out.insert("_meta".into(), meta.clone());
        }
        if let Some(field) = &self.data_stream {
            out.insert(
                "data_stream".into(),
                json!({"timestamp_field": {"name": field}}),
            );
        }
        Value::Object(out)
    }

    fn matches(&self, index: &str) -> bool {
        self.index_patterns
            .iter()
            .any(|pattern| glob_matches(pattern, index))
    }

    /// Whether some index could match both templates: a pattern of one matches a pattern of the other.
    fn overlaps(&self, other: &Self) -> bool {
        self.index_patterns.iter().any(|mine| {
            other
                .index_patterns
                .iter()
                .any(|theirs| glob_matches(mine, theirs) || glob_matches(theirs, mine))
        })
    }
}

/// The templates, loaded from `templates.json` (or `component_templates.json`) on first use.
#[derive(Debug)]
pub struct Templates {
    dir: PathBuf,
    file: &'static str,
    /// `index template` or `component template`, as messages name them.
    kind: &'static str,
    map: Mutex<Option<BTreeMap<String, IndexTemplate>>>,
}

impl Templates {
    /// The index templates in `data_dir`.
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.to_owned(),
            file: FILE,
            kind: "index template",
            map: Mutex::new(None),
        }
    }

    /// The component templates in `data_dir`.
    #[must_use]
    pub fn components(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.to_owned(),
            file: COMPONENT_FILE,
            kind: "component template",
            map: Mutex::new(None),
        }
    }

    /// Stores `template` as `name`; with `create_only`, only when `name` is new.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` when `name` exists and `create_only` is set, or when another template with the
    /// same priority has overlapping patterns; `i_o_exception`.
    pub fn put(
        &self,
        name: &str,
        template: IndexTemplate,
        create_only: bool,
    ) -> Result<(), IndexError> {
        self.put_for(name, template, create_only, &BTreeSet::new())
    }

    /// [`Templates::put`], unless one of the data streams `streams` would then have no template.
    pub(crate) fn put_for(
        &self,
        name: &str,
        template: IndexTemplate,
        create_only: bool,
        streams: &BTreeSet<String>,
    ) -> Result<(), IndexError> {
        self.change(|map| {
            if create_only && map.contains_key(name) {
                return Err(IndexError::illegal_argument(format!(
                    "{} [{name}] already exists",
                    self.kind
                )));
            }
            let priority = template.priority.unwrap_or(0);
            let clashes: Vec<(&String, &IndexTemplate)> = map
                .iter()
                .filter(|(other, existing)| {
                    other.as_str() != name
                        && existing.priority.unwrap_or(0) == priority
                        && existing.overlaps(&template)
                })
                .collect();
            if !clashes.is_empty() {
                let names: Vec<&str> = clashes.iter().map(|(other, _)| other.as_str()).collect();
                let patterns: Vec<String> = clashes
                    .iter()
                    .map(|(other, existing)| format!("{other} => [{}]", existing.index_patterns.join(", ")))
                    .collect();
                return Err(IndexError::illegal_argument(format!(
                    "index template [{name}] has index patterns [{}] matching patterns from existing templates [{}] \
                     with patterns ({}) that have the same priority [{priority}], multiple index templates may not \
                     match during index creation, please use a different priority",
                    template.index_patterns.join(", "),
                    names.join(", "),
                    patterns.join(","),
                )));
            }
            let refused = template.leaves_streams(name);
            map.insert(name.to_owned(), template);
            data_stream::check_streams(map, streams, &refused)
        })
    }

    /// The templates `names` selects (a comma list of names and `*` globs; every template when `None`), sorted.
    ///
    /// # Errors
    ///
    /// 404 `resource_not_found_exception` when a concrete name is missing; `i_o_exception`.
    pub fn get(&self, names: Option<&str>) -> Result<Vec<(String, IndexTemplate)>, IndexError> {
        let mut guard = self.lock();
        let map = self.loaded(&mut guard)?;
        let Some(names) = names else {
            return Ok(map
                .iter()
                .map(|(name, template)| (name.clone(), template.clone()))
                .collect());
        };
        for part in names.split(',') {
            if !part.contains('*') && !map.contains_key(part) {
                return Err(IndexError::of(
                    ErrorKind::ResourceNotFoundException,
                    format!("{} matching [{part}] not found", self.kind),
                ));
            }
        }
        Ok(map
            .iter()
            .filter(|(name, _)| names.split(',').any(|part| glob_matches(part, name)))
            .map(|(name, template)| (name.clone(), template.clone()))
            .collect())
    }

    /// # Errors
    ///
    /// 404 `index_template_missing_exception`; `i_o_exception`.
    pub fn delete(&self, name: &str) -> Result<(), IndexError> {
        self.delete_for(name, &BTreeSet::new())
    }

    /// [`Templates::delete`], unless one of the data streams `streams` uses the template.
    pub(crate) fn delete_for(
        &self,
        name: &str,
        streams: &BTreeSet<String>,
    ) -> Result<(), IndexError> {
        self.change(|map| {
            data_stream::check_unused(map, streams, name)?;
            map.remove(name).map(|_| ()).ok_or_else(|| {
                IndexError::of(
                    ErrorKind::IndexTemplateMissingException,
                    format!("index_template [{name}] missing"),
                )
            })
        })
    }

    /// The template a new index named `index` gets, and its name: the matching one with the highest priority. An index created
    /// `hidden` gets none that matches every index.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the templates cannot be read.
    pub fn matching(
        &self,
        index: &str,
        hidden: bool,
    ) -> Result<Option<(String, IndexTemplate)>, IndexError> {
        let mut guard = self.lock();
        let map = self.loaded(&mut guard)?;
        Ok(best(map, index, hidden).map(|(name, template)| (name.clone(), template.clone())))
    }

    fn change(
        &self,
        apply: impl FnOnce(&mut BTreeMap<String, IndexTemplate>) -> Result<(), IndexError>,
    ) -> Result<(), IndexError> {
        let mut guard = self.lock();
        let mut next = self.loaded(&mut guard)?.clone();
        apply(&mut next)?;
        atomic_file::write(
            &self.dir,
            self.file,
            &serde_json::to_vec(&next).map_err(io::Error::other)?,
        )?;
        *guard = Some(next);
        Ok(())
    }

    pub(super) fn loaded<'a>(
        &self,
        guard: &'a mut MutexGuard<'_, Option<BTreeMap<String, IndexTemplate>>>,
    ) -> Result<&'a BTreeMap<String, IndexTemplate>, IndexError> {
        if guard.is_none() {
            let map = match crate::atomic_file::read(&self.dir.join(self.file)) {
                Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
                Err(err) if err.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
                Err(err) => return Err(err.into()),
            };
            **guard = Some(map);
        }
        Ok(guard
            .as_ref()
            .unwrap_or_else(|| unreachable!("loaded above")))
    }

    /// Forgets the templates in memory, so the next use reads `templates.json` again (ADR 0022).
    pub fn reload(&self) {
        *self.lock() = None;
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, Option<BTreeMap<String, IndexTemplate>>> {
        self.map
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Of the templates in `map` that match `index`, the one with the highest priority.
fn best<'a>(
    map: &'a BTreeMap<String, IndexTemplate>,
    index: &str,
    hidden: bool,
) -> Option<(&'a String, &'a IndexTemplate)> {
    map.iter()
        .filter(|(_, template)| template.matches(index) && !(hidden && template.is_global()))
        .max_by_key(|(_, template)| template.priority.unwrap_or(0))
}

#[cfg(test)]
mod tests;
