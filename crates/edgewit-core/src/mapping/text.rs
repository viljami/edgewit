//! The `text` field type (M8, ADR 0011): its analyzers and its multi-fields (`fields`).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/text/>

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{
    FieldType, Mappings, Options, Properties,
    match_only::{self, MATCH_ONLY},
    options, parse_field,
};
use crate::{
    analysis::{
        Analyzer, builtin, params,
        registry::{Analyzers, DEFAULT, DEFAULT_SEARCH, DEFAULT_SEARCH_QUOTED},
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
    /// The analyzer for phrases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_quote_analyzer: Option<String>,
    /// The positions between two values; the analyzer's when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_increment_gap: Option<i32>,
    /// Multi-fields: the same value indexed again as other types, at `{field}.{name}`.
    #[serde(default, skip_serializing_if = "Properties::is_empty")]
    pub fields: Properties,
    /// Whether it is a `match_only_text` field ([`super::match_only`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub match_only: bool,
    #[serde(skip)]
    bound: Bound,
}

/// The analyzers that a field's names stand for in its index. It follows from the names, so that two are always equal.
#[derive(Debug, Clone, Default)]
struct Bound {
    index: Option<Analyzer>,
    search: Option<Analyzer>,
    phrase: Option<Analyzer>,
    /// Whether the index has a `default_search`, which queries have before the field's `analyzer`.
    default_search: bool,
    /// Whether it has a `default_search_quoted`, which phrases have before the analyzer for other queries.
    default_search_quoted: bool,
}

/// What a query looks for: a field may read the text of phrases with an analyzer of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seeks {
    Words,
    Phrase,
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
    pub fn query_analyzer(
        &self,
        field: &TextField,
        name: Option<&str>,
        seeks: Seeks,
    ) -> Option<Analyzer> {
        match name {
            Some(name) => self.analyzers.analyzer(name),
            None => Some(field.analyzer_of(seeks)),
        }
    }
}

impl TextField {
    pub(super) fn of_match_only() -> Self {
        Self {
            match_only: true,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn type_name(&self) -> &'static str {
        if self.match_only { MATCH_ONLY } else { "text" }
    }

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

    /// The analyzer for the text of a query that looks for words or for a phrase. That of a phrase is
    /// `search_quote_analyzer`, else the index's `default_search_quoted`, else the one for words.
    #[must_use]
    pub fn analyzer_of(&self, seeks: Seeks) -> Analyzer {
        match (seeks, &self.bound.phrase) {
            (Seeks::Phrase, Some(phrase)) => phrase.clone(),
            _ => self.search_analyzer(),
        }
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

    /// The name of the analyzer for phrases when the field names none.
    fn default_phrase_name(&self) -> &str {
        if self.bound.default_search_quoted {
            DEFAULT_SEARCH_QUOTED
        } else {
            self.search_name()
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
        let find = |name: &str| find(analyzers, name);
        let index = find(self.index_name())?;
        index.check_mode("index time")?;
        let default_search = analyzers.default_search();
        self.bound.default_search = default_search.is_some();
        let search = match self.search_analyzer.as_deref() {
            Some(name) => find(name)?,
            None => default_search.unwrap_or_else(|| index.clone()),
        };
        let default_phrase = analyzers.default_search_quoted();
        self.bound.default_search_quoted = default_phrase.is_some();
        self.bound.phrase = Some(match self.search_quote_analyzer.as_deref() {
            Some(name) => find(name)?,
            None => default_phrase.unwrap_or_else(|| search.clone()),
        });
        self.bound.search = Some(search);
        self.bound.index = Some(match self.position_increment_gap {
            Some(gap) => index.with_gap(gap),
            None => index,
        });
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
        const OWN: [&str; 4] = [
            "analyzer",
            "search_analyzer",
            "search_quote_analyzer",
            "position_increment_gap",
        ];
        if value.is_null() && OWN.contains(&param) {
            return Err(IndexError::mapper_parsing(format!(
                "[{param}] on mapper [{}] of type [{}] must not have a [null] value",
                last(path),
                self.type_name()
            )));
        }
        if self.match_only
            && let Some(known) = match_only::set(param, value)?
        {
            return if known {
                Ok(true)
            } else {
                Err(options::unknown(param, last(path), self.type_name()))
            };
        }
        match param {
            "analyzer" => self.analyzer = Some(params::text(value)),
            "search_analyzer" => self.search_analyzer = Some(params::text(value)),
            "search_quote_analyzer" => self.search_quote_analyzer = Some(params::text(value)),
            "position_increment_gap" => self.position_increment_gap = gap(value, path)?,
            "fields" => self.fields = multi_fields(value, path, options)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The parameters that an existing field keeps, as OpenSearch shows them when they would change.
    pub(super) fn fixed_params(&self) -> [(&'static str, String); 2] {
        [
            ("analyzer", self.index_name().to_owned()),
            (
                "position_increment_gap",
                self.position_increment_gap.unwrap_or(-1).to_string(),
            ),
        ]
    }

    /// The field as `GET /{index}/_mapping` shows it.
    pub(super) fn render(&self, render_properties: &dyn Fn(&Properties) -> Value) -> Value {
        let mut out = Map::new();
        out.insert("type".to_owned(), self.type_name().into());
        let index = self.index_name();
        let default = if self.bound.default_search {
            DEFAULT_SEARCH
        } else {
            index
        };
        let search = self.search_name();
        let default_phrase = self.default_phrase_name();
        let phrase = self
            .search_quote_analyzer
            .as_deref()
            .unwrap_or(default_phrase);
        if index != DEFAULT || search != index || phrase != index {
            out.insert("analyzer".to_owned(), index.into());
        }
        if search != default || phrase != search {
            out.insert("search_analyzer".to_owned(), search.into());
        }
        if phrase != default_phrase {
            out.insert("search_quote_analyzer".to_owned(), phrase.into());
        }
        if let Some(gap) = self.position_increment_gap {
            out.insert("position_increment_gap".to_owned(), gap.into());
        }
        if !self.fields.is_empty() {
            out.insert("fields".to_owned(), render_properties(&self.fields));
        }
        out.into()
    }
}

/// `field`, unless it has a `position_increment_gap` and its other parameters leave its positions out.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub(super) fn checked(
    field: FieldType,
    path: &str,
    options: &Options,
) -> Result<FieldType, IndexError> {
    let index = options.get(path).and_then(|options| options.get("index"));
    if let FieldType::Text(text) = &field
        && text.position_increment_gap.is_some()
        && index == Some(&Value::Bool(false))
    {
        return Err(IndexError::illegal_argument(format!(
            "Cannot set position_increment_gap on field [{}] without positions enabled",
            last(path)
        )));
    }
    Ok(field)
}

/// The analyzer `name` for a field.
///
/// # Errors
///
/// Those of [`TextField::bind`].
pub(super) fn find(analyzers: &Analyzers, name: &str) -> Result<Analyzer, IndexError> {
    analyzers.analyzer(name).ok_or_else(|| {
        if builtin::opensearch_only(name) {
            IndexError::mapper_parsing(format!("analyzer [{name}] is not supported by Edgewit"))
        } else {
            IndexError::illegal_argument(format!(
                "analyzer [{name}] has not been configured in mappings"
            ))
        }
    })
}

/// The last name in `path`, which is the one that OpenSearch's errors show.
fn last(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// A field's `position_increment_gap`; `None` for -1, which stands for the analyzer's.
fn gap(value: &Value, path: &str) -> Result<Option<i32>, IndexError> {
    let gap = match value {
        Value::Number(number) => {
            let number = number.as_f64().unwrap_or_default();
            if number.fract() != 0.0 {
                let why = format!("{number} is not an integer value");
                return Err(IndexError::illegal_argument(why));
            }
            // A whole number has no fraction in Rust's text of it either: `3.0` is `3`.
            let whole = number.to_string().parse();
            whole.map_err(|_| IndexError::illegal_argument("integer overflow"))?
        }
        other => {
            let text = params::text(other);
            text.parse().map_err(|_| IndexError::number_format(&text))?
        }
    };
    if gap < -1 {
        return Err(IndexError::mapper_parsing(format!(
            "[position_increment_gap] on field [{path}] must be 0 or more in Edgewit, got [{gap}]"
        )));
    }
    Ok((gap != -1).then_some(gap))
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
        if matches!(field, FieldType::Object(_) | FieldType::FlatObject) {
            return Err(IndexError::mapper_parsing(format!(
                "Type [{}] cannot be used in multi field [{name}]",
                field.name()
            )));
        }
        if matches!(field, FieldType::Alias(_)) {
            return Err(IndexError::mapper_parsing(
                "Type [alias] cannot be used in multi field",
            ));
        }
        properties.insert(name.clone(), field);
    }
    Ok(properties)
}

#[cfg(test)]
mod tests;
