//! Component templates: `PUT|GET|HEAD|DELETE /_component_template/{name}`. A component template holds settings,
//! mappings and aliases that index templates take in through `composed_of`. They are kept as [`IndexTemplate`]s
//! without patterns, in `component_templates.json`.
//! <https://docs.opensearch.org/3.10/im-plugin/index-templates/#composable-index-templates>

use serde_json::{Map, Value, json};

use super::{IndexTemplate, Templates, body};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{self, Field},
};

/// Parses a component template body for template `name`.
///
/// # Errors
///
/// `invalid_index_template_exception` for a name with capitals, `x_content_parse_exception` for an unknown key,
/// `illegal_argument_exception` without `template`, and the create body's errors.
pub fn parse(name: &str, body: &[u8]) -> Result<IndexTemplate, IndexError> {
    let text = String::from_utf8_lossy(body);
    let node = json_tree::parse(&text).map_err(|err| {
        IndexError::of(
            ErrorKind::JsonParseException,
            format!("failed to parse the request body: {err}"),
        )
    })?;
    if name.to_lowercase() != name {
        return Err(IndexError::of(
            ErrorKind::InvalidIndexTemplateException,
            format!(
                "index_template [{name}] invalid, cause [Validation Failed: 1: name must be lower cased;]"
            ),
        ));
    }
    let mut template = IndexTemplate {
        index_patterns: Vec::new(),
        settings: None,
        mappings: None,
        aliases: None,
        priority: None,
        version: None,
        meta: None,
        composed_of: Vec::new(),
        data_stream: None,
    };
    let mut has_template = false;
    for field in node.fields().unwrap_or_default() {
        match field.name.as_str() {
            "template" => {
                body::set_template(&mut template, &field.value)?;
                has_template = true;
            }
            "version" => {
                template.version = Some(
                    field
                        .value
                        .to_value()
                        .as_u64()
                        .ok_or_else(|| unknown(field))?,
                );
            }
            "_meta" => template.meta = Some(field.value.to_value()),
            _ => return Err(unknown(field)),
        }
    }
    if !has_template {
        return Err(IndexError::illegal_argument("Required [template]"));
    }
    body::check_mappings(&template)?;
    Ok(template)
}

fn unknown(field: &Field) -> IndexError {
    IndexError::x_content(
        field.pos,
        "component_template",
        &format!("unknown field [{}]", field.name),
        None,
    )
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
        let mut guard = self.lock();
        let map = self.loaded(&mut guard)?;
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
        body::check_analyzers(&composed).map_err(invalid)?;
        body::check_mappings(&composed).map_err(|error| {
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
        let mut guard = self.lock();
        let map = self.loaded(&mut guard)?;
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
