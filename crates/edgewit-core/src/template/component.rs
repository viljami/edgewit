//! Component templates: `PUT|GET|HEAD|DELETE /_component_template/{name}`. A component template holds settings,
//! mappings and aliases that index templates take in through `composed_of`. They are kept as [`IndexTemplate`]s
//! without patterns, in `component_templates.json`.
//! <https://docs.opensearch.org/3.10/im-plugin/index-templates/#composable-index-templates>

use serde_json::{Map, Value, json};

use super::{IndexTemplate, Templates, body, checks, read};
use crate::error::IndexError;

/// Parses a component template body for template `name`.
///
/// # Errors
///
/// `invalid_index_template_exception` for a name with capitals, `x_content_parse_exception` for an unknown key,
/// `illegal_argument_exception` without `template`, and the create body's errors.
pub fn parse(name: &str, body: &[u8]) -> Result<IndexTemplate, IndexError> {
    let mut template = read::component_template(body)?;
    body::check_values(&template)?;
    checks::check(name, &mut template)?;
    body::check_parts(&template)?;
    Ok(template)
}

/// A component template as `GET /_component_template` shows it: `template` always, then `version` and `_meta`.
#[must_use]
pub fn render(template: &IndexTemplate) -> Value {
    let mut inner = Map::new();
    if let Some(settings) = &template.settings {
        inner.insert("settings".into(), body::nest(settings));
    }
    if let Some(mappings) = &template.mappings {
        inner.insert("mappings".into(), mappings.clone());
    }
    if let Some(aliases) = &template.aliases {
        inner.insert("aliases".into(), Value::Object(aliases.clone()));
    }
    let mut out = Map::new();
    out.insert("template".into(), Value::Object(inner));
    if let Some(version) = template.version {
        out.insert("version".into(), version.into());
    }
    if let Some(meta) = &template.meta {
        out.insert("_meta".into(), meta.clone());
    }
    json!(out)
}

impl Templates {
    /// The names in `names` that are not stored here.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the templates cannot be read.
    pub fn missing(&self, names: &[String]) -> Result<Vec<String>, IndexError> {
        let mut guard = self.store.lock();
        let map = self.store.loaded(&mut guard)?;
        Ok(names
            .iter()
            .filter(|name| !map.contains_key(*name))
            .cloned()
            .collect())
    }

    /// Refuses the index template `name` when an index made from it and its component templates would have larger
    /// mappings than its settings allow, or analyzers that cannot be built or do not exist.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`, caused by the index's own; `i_o_exception`.
    pub fn check_composed(&self, name: &str, template: &IndexTemplate) -> Result<(), IndexError> {
        let invalid = |cause: IndexError| {
            let with = if template.composed_of.is_empty() {
                String::new()
            } else {
                format!(
                    " with component templates [{}]",
                    template.composed_of.join(", ")
                )
            };
            let invalid = IndexError::illegal_argument(format!(
                "composable template [{name}] template after composition{with} is invalid"
            ));
            // The root cause is this error too, without what caused it.
            invalid.clone().rooted_in(invalid).with_caused_by(cause)
        };
        let composed = self.compose(template.clone())?;
        body::check_settings(&composed).map_err(invalid)?;
        body::check_filters(&composed).map_err(invalid)?;
        body::mappings(&composed).map(drop).map_err(|error| {
            invalid(
                IndexError::illegal_argument(format!("invalid composite mappings for [{name}]"))
                    .with_caused_by(error),
            )
        })
    }

    /// `template` with the component templates it is composed of under it, in order: each one's settings, mappings
    /// and aliases go over the ones before, and the template's own over them all. A component deleted since is
    /// skipped.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the component templates cannot be read.
    pub fn compose(&self, template: IndexTemplate) -> Result<IndexTemplate, IndexError> {
        if template.composed_of.is_empty() {
            return Ok(template);
        }
        let mut guard = self.store.lock();
        let map = self.store.loaded(&mut guard)?;
        let mut composed = IndexTemplate {
            settings: None,
            mappings: None,
            aliases: None,
            ..template.clone()
        };
        let layers = template
            .composed_of
            .iter()
            .filter_map(|name| map.get(name))
            .chain(std::iter::once(&template));
        for layer in layers {
            if let Some(settings) = &layer.settings {
                composed
                    .settings
                    .get_or_insert_with(Default::default)
                    .extend(settings.clone());
            }
            if let Some(mappings) = &layer.mappings {
                match &mut composed.mappings {
                    Some(base) => body::deep_merge(base, mappings),
                    None => composed.mappings = Some(mappings.clone()),
                }
            }
            if let Some(aliases) = &layer.aliases {
                composed
                    .aliases
                    .get_or_insert_with(Map::new)
                    .extend(aliases.clone());
            }
        }
        Ok(composed)
    }
}

#[cfg(test)]
mod tests;
