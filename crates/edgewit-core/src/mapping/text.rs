//! The `text` field type (M8, ADR 0011): its analyzers and its multi-fields (`fields`).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/text/>

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{FieldType, Options, Properties, parse_field};
use crate::{analysis::Analyzer, error::IndexError};

/// A `text` field's parameters. Analyzer names are kept as given, so GET shows them as OpenSearch does.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextField {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analyzer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_analyzer: Option<String>,
    /// Multi-fields: the same value indexed again as other types, at `{field}.{name}`.
    #[serde(default, skip_serializing_if = "Properties::is_empty")]
    pub fields: Properties,
}

impl TextField {
    /// The analyzer that indexes values.
    #[must_use]
    pub fn index_analyzer(&self) -> Analyzer {
        resolve(self.analyzer.as_deref())
    }

    /// The analyzer for query text: `search_analyzer`, else `analyzer`.
    #[must_use]
    pub fn search_analyzer(&self) -> Analyzer {
        resolve(self.named_search_analyzer())
    }

    /// The name the mapping gives the analyzer for query text, if it gives one.
    #[must_use]
    pub fn named_search_analyzer(&self) -> Option<&str> {
        self.search_analyzer.as_deref().or(self.analyzer.as_deref())
    }

    /// Whether its values or the queries on it are stemmed.
    #[must_use]
    pub fn stems(&self) -> bool {
        self.index_analyzer().stems() || self.search_analyzer().stems()
    }

    /// Sets the parameter `param` from `value`; `false` for a parameter `text` does not have.
    pub(super) fn set(
        &mut self,
        param: &str,
        value: &Value,
        path: &str,
        options: &mut Options,
    ) -> Result<bool, IndexError> {
        match param {
            "analyzer" => self.analyzer = Some(analyzer_name(value)?),
            "search_analyzer" => self.search_analyzer = Some(analyzer_name(value)?),
            "fields" => self.fields = multi_fields(value, path, options)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The field as `GET /{index}/_mapping` shows it.
    pub(super) fn render(&self, render_properties: &dyn Fn(&Properties) -> Value) -> Value {
        let mut out = Map::new();
        out.insert("type".to_owned(), "text".into());
        if let Some(analyzer) = &self.analyzer {
            out.insert("analyzer".to_owned(), analyzer.clone().into());
        }
        if let Some(analyzer) = &self.search_analyzer {
            out.insert("search_analyzer".to_owned(), analyzer.clone().into());
        }
        if !self.fields.is_empty() {
            out.insert("fields".to_owned(), render_properties(&self.fields));
        }
        out.into()
    }
}

fn resolve(name: Option<&str>) -> Analyzer {
    name.and_then(Analyzer::named).unwrap_or(Analyzer::Standard)
}

/// An analyzer name Edgewit has. An OpenSearch built-in it lacks is refused as not supported, any other name with
/// OpenSearch's own message.
fn analyzer_name(value: &Value) -> Result<String, IndexError> {
    let name = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    if Analyzer::opensearch_only(&name) {
        return Err(IndexError::mapper_parsing(format!(
            "analyzer [{name}] is not supported by Edgewit"
        )));
    }
    if Analyzer::named(&name).is_none() {
        return Err(IndexError::illegal_argument(format!(
            "analyzer [{name}] has not been configured in mappings"
        )));
    }
    Ok(name)
}

/// The `fields` object: leaf fields only, as OpenSearch refuses objects there.
fn multi_fields(
    value: &Value,
    path: &str,
    options: &mut Options,
) -> Result<Properties, IndexError> {
    let fields = value.as_object().ok_or_else(|| {
        IndexError::mapper_parsing(format!(
            "Expected map for property [fields] but got [{value}]"
        ))
    })?;
    let mut properties = Properties::new();
    for (name, definition) in fields {
        let field = parse_field(name, &format!("{path}.{name}"), definition, options)?;
        if matches!(field, FieldType::Object(_)) {
            return Err(IndexError::mapper_parsing(format!(
                "Type [object] cannot be used in multi field [{name}]"
            )));
        }
        properties.insert(name.clone(), field);
    }
    Ok(properties)
}

#[cfg(test)]
mod tests;
