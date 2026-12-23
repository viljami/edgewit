//! The `text` field type (M8, ADR 0011): its analyzers and its multi-fields (`fields`).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/text/>

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{FieldType, Mappings, Options, Properties, parse_field};
use crate::{
    analysis::{
        Analyzer, builtin, params,
        registry::{Analyzers, DEFAULT, DEFAULT_SEARCH},
    },
    error::IndexError,
};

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
    #[serde(skip)]
    bound: Bound,
}

/// The analyzers that a field's names stand for in its index. It follows from the names, so that two are always equal.
#[derive(Debug, Clone, Default)]
struct Bound {
    index: Option<Analyzer>,
    search: Option<Analyzer>,
    /// Whether the index has a `default_search`, which queries have before the field's `analyzer`.
    default_search: bool,
}

impl PartialEq for Bound {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Bound {}

impl Mappings {
    /// The analyzer for the text of a query on `field`: the one the query names, else the field's; `None` when there is
    /// none with that name.
    #[must_use]
    pub fn query_analyzer(&self, field: &TextField, name: Option<&str>) -> Option<Analyzer> {
        match name {
            Some(name) => self.analyzers.analyzer(name),
            None => Some(field.search_analyzer()),
        }
    }
}

impl TextField {
    /// The analyzer that indexes values.
    #[must_use]
    pub fn index_analyzer(&self) -> Analyzer {
        self.bound.index.clone().unwrap_or_else(Analyzer::standard)
    }

    /// The analyzer for query text: `search_analyzer`, else the index's `default_search`, else `analyzer`.
    #[must_use]
    pub fn search_analyzer(&self) -> Analyzer {
        self.bound.search.clone().unwrap_or_else(Analyzer::standard)
    }

    /// The name of the analyzer for query text. As in OpenSearch, two fields have the same one when it has the same name.
    #[must_use]
    pub fn search_name(&self) -> &str {
        match self.search_analyzer.as_deref() {
            Some(name) => name,
            None if self.bound.default_search => DEFAULT_SEARCH,
            None => self.index_name(),
        }
    }

    pub(super) fn index_name(&self) -> &str {
        self.analyzer.as_deref().unwrap_or(DEFAULT)
    }

    /// Finds the field's analyzers among `analyzers`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a name that there is no analyzer for, and Edgewit's
    /// `mapper_parsing_exception` for a built-in one that only OpenSearch has.
    pub(super) fn bind(&mut self, analyzers: &Analyzers) -> Result<(), IndexError> {
        let find = |name: &str| {
            analyzers.analyzer(name).ok_or_else(|| {
                if builtin::opensearch_only(name) {
                    IndexError::mapper_parsing(format!(
                        "analyzer [{name}] is not supported by Edgewit"
                    ))
                } else {
                    IndexError::illegal_argument(format!(
                        "analyzer [{name}] has not been configured in mappings"
                    ))
                }
            })
        };
        let index = find(self.index_name())?;
        let default_search = analyzers.default_search();
        self.bound.default_search = default_search.is_some();
        self.bound.search = Some(match self.search_analyzer.as_deref() {
            Some(name) => find(name)?,
            None => default_search.unwrap_or_else(|| index.clone()),
        });
        self.bound.index = Some(index);
        Ok(())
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
            "analyzer" => self.analyzer = Some(params::text(value)),
            "search_analyzer" => self.search_analyzer = Some(params::text(value)),
            "fields" => self.fields = multi_fields(value, path, options)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The field as `GET /{index}/_mapping` shows it.
    pub(super) fn render(&self, render_properties: &dyn Fn(&Properties) -> Value) -> Value {
        let mut out = Map::new();
        out.insert("type".to_owned(), "text".into());
        let index = self.index_name();
        let default = if self.bound.default_search {
            "default_search"
        } else {
            index
        };
        let search = self.search_analyzer.as_deref().unwrap_or(default);
        if index != DEFAULT || search != index {
            out.insert("analyzer".to_owned(), index.into());
        }
        if search != default {
            out.insert("search_analyzer".to_owned(), search.into());
        }
        if !self.fields.is_empty() {
            out.insert("fields".to_owned(), render_properties(&self.fields));
        }
        out.into()
    }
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
