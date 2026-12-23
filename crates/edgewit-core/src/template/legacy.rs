//! Legacy index templates (ADR 0200): `PUT|POST|GET|HEAD|DELETE /_template/{name}`. A new index that no composable template
//! matches gets every legacy one that does, those with a higher `order` over the others.
//! <https://docs.opensearch.org/3.10/im-plugin/index-templates/>

mod mappings;
mod parse;

use std::{cmp::Reverse, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use self::parse::parse;
use super::{IndexTemplate, body, store::Store};
use crate::{
    catalog::glob_matches,
    error::{ErrorKind, IndexError},
    settings::HIDDEN,
};

/// Where legacy templates are kept, next to `templates.json`.
pub const FILE: &str = "legacy_templates.json";

/// A legacy template as stored: its order and version, and the rest as a composable template has it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LegacyTemplate {
    #[serde(default)]
    pub order: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i32>,
    #[serde(flatten)]
    pub parts: IndexTemplate,
}

impl LegacyTemplate {
    /// The template as `GET /_template` shows it, with `flat` its settings by their whole names.
    #[must_use]
    pub fn render(&self, flat: bool) -> Value {
        let settings = self.parts.settings.clone().unwrap_or_default();
        let mut out = json!({
            "order": self.order,
            "index_patterns": self.parts.index_patterns,
            "settings": if flat { json!(settings) } else { body::nest(&settings) },
            "mappings": self.parts.mappings.clone().unwrap_or_else(|| json!({})),
            "aliases": self.parts.aliases.clone().unwrap_or_default(),
        });
        if let Some(version) = self.version {
            out["version"] = version.into();
        }
        out
    }

    /// The value of `index.hidden` that it gives an index.
    fn hidden(&self) -> Option<bool> {
        let settings = self.parts.settings.as_ref()?;
        settings.get(HIDDEN).map(|value| value == "true")
    }
}

/// The legacy templates.
#[derive(Debug)]
pub struct LegacyTemplates(Store<LegacyTemplate>);

impl LegacyTemplates {
    /// The legacy templates in `data_dir`.
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self(Store::new(data_dir, FILE))
    }

    /// Stores `template` as `name`; with `create_only`, only when `name` is new.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` when `name` exists and `create_only` is set; `i_o_exception`.
    pub fn put(
        &self,
        name: &str,
        template: LegacyTemplate,
        create_only: bool,
    ) -> Result<(), IndexError> {
        self.0.change(|map| {
            if create_only && map.contains_key(name) {
                return Err(IndexError::illegal_argument(format!(
                    "index_template [{name}] already exists"
                )));
            }
            map.insert(name.to_owned(), template);
            Ok(())
        })
    }

    /// The templates `names` selects (a comma list of names and `*` globs; every template when `None`), sorted.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn get(&self, names: Option<&str>) -> Result<Vec<(String, LegacyTemplate)>, IndexError> {
        let mut guard = self.0.lock();
        let is_named = |name: &str| {
            names.is_none_or(|names| names.split(',').any(|part| glob_matches(part, name)))
        };
        Ok(self
            .0
            .loaded(&mut guard)?
            .iter()
            .filter(|(name, _)| is_named(name))
            .map(|(name, template)| (name.clone(), template.clone()))
            .collect())
    }

    /// Deletes the templates that `name`, which may have `*` globs, matches.
    ///
    /// # Errors
    ///
    /// 404 `index_template_missing_exception` when there is none, but for `*`; `i_o_exception`.
    pub fn delete(&self, name: &str) -> Result<(), IndexError> {
        self.0.change(|map| {
            let before = map.len();
            map.retain(|template, _| !glob_matches(name, template));
            if map.len() == before && name != "*" {
                return Err(IndexError::of(
                    ErrorKind::IndexTemplateMissingException,
                    format!("index_template [{name}] missing"),
                ));
            }
            Ok(())
        })
    }

    /// The create body of a new index `index`: `body` over the templates that match. An index that `body` or a template hides
    /// gets none that matches every index.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the templates cannot be read.
    pub fn apply(&self, index: &str, body: &[u8]) -> Result<Vec<u8>, IndexError> {
        let mut guard = self.0.lock();
        let mut matching: Vec<&LegacyTemplate> = self
            .0
            .loaded(&mut guard)?
            .values()
            .filter(|template| template.parts.matches(index))
            .collect();
        matching.sort_by_key(|template| Reverse(template.order));
        let is_hidden = super::hidden::given(body)
            .or_else(|| matching.iter().find_map(|template| template.hidden()))
            .unwrap_or(false);
        matching.retain(|template| !(is_hidden && template.parts.is_global()));
        Ok(match matching.split_first() {
            None => body.to_vec(),
            Some((highest, others)) => {
                let mut all = highest.parts.clone();
                for template in others {
                    fill(&mut all, &template.parts);
                }
                name_aliases(&mut all, index);
                body::merge_with(&all, body, mappings::over)
            }
        })
    }

    /// Forgets the templates in memory, so the next use reads their file again (ADR 0022).
    pub fn reload(&self) {
        self.0.reload();
    }
}

/// Adds what `lower` has and `template` does not.
fn fill(template: &mut IndexTemplate, lower: &IndexTemplate) {
    let mut settings = lower.settings.clone().unwrap_or_default();
    settings.extend(template.settings.take().unwrap_or_default());
    template.settings = Some(settings);
    let mut aliases = lower.aliases.clone().unwrap_or_default();
    aliases.extend(template.aliases.take().unwrap_or_default());
    template.aliases = Some(aliases);
    template.mappings = match (template.mappings.take(), &lower.mappings) {
        (Some(own), Some(lower)) => Some(mappings::over(lower, &own)),
        (own, lower) => own.or_else(|| lower.clone()),
    };
}

/// Puts the name of the index where an alias has `{index}`.
fn name_aliases(template: &mut IndexTemplate, index: &str) {
    if let Some(aliases) = &mut template.aliases {
        *aliases = std::mem::take(aliases)
            .into_iter()
            .map(|(name, alias)| (name.replace("{index}", index), alias))
            .collect::<Map<_, _>>();
    }
}

#[cfg(test)]
mod tests;
