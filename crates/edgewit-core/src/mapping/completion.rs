//! The `completion` field type (ADR 0166).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/completion/>

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub mod contexts;

pub use contexts::{ContextField, ContextKind};

use super::text::find;
use crate::{
    analysis::{Analyzer, params, registry::Analyzers},
    completion::Reads,
    error::{ErrorKind, IndexError},
};

/// The analyzer of a field that names none.
const ANALYZER: &str = "simple";

/// Parameters that OpenSearch still takes from old mappings, and forgets.
const WITHOUT_EFFECT: [&str; 5] = [
    "index",
    "doc_values",
    "store",
    "index_options",
    "similarity",
];

/// A `completion` field's parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionField {
    pub analyzer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_analyzer: Option<String>,
    pub preserve_separators: bool,
    pub preserve_position_increments: bool,
    /// The longest text it keeps, in UTF-16 units.
    pub max_input_length: usize,
    /// What its texts belong to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contexts: Vec<ContextField>,
    #[serde(skip)]
    bound: Bound,
}

/// The analyzers that the names stand for in the index. They follow from the names, so that two are always equal.
#[derive(Debug, Clone, Default)]
struct Bound {
    index: Option<Analyzer>,
    search: Option<Analyzer>,
}

impl PartialEq for Bound {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Bound {}

impl Default for CompletionField {
    fn default() -> Self {
        Self {
            analyzer: ANALYZER.to_owned(),
            search_analyzer: None,
            preserve_separators: true,
            preserve_position_increments: true,
            max_input_length: 50,
            contexts: Vec::new(),
            bound: Bound::default(),
        }
    }
}

impl CompletionField {
    /// The analyzer that indexes values.
    #[must_use]
    pub fn index_analyzer(&self) -> Analyzer {
        self.bound.index.clone().unwrap_or_else(Analyzer::standard)
    }

    /// The analyzer for the text to complete.
    #[must_use]
    pub fn search_analyzer(&self) -> Analyzer {
        self.bound.search.clone().unwrap_or_else(Analyzer::standard)
    }

    /// How the words of a text are put on a line.
    #[must_use]
    pub fn reads(&self) -> Reads {
        Reads {
            separators: self.preserve_separators,
            gaps: self.preserve_position_increments,
        }
    }

    fn search_name(&self) -> &str {
        self.search_analyzer.as_deref().unwrap_or(&self.analyzer)
    }

    /// Finds the field's analyzers among `analyzers`.
    ///
    /// # Errors
    ///
    /// As a `text` field's.
    pub(super) fn bind(&mut self, analyzers: &Analyzers) -> Result<(), IndexError> {
        let index = find(analyzers, &self.analyzer)?;
        index.check_mode("index time")?;
        self.bound.search = Some(find(analyzers, self.search_name())?);
        self.bound.index = Some(index);
        Ok(())
    }

    /// Sets the parameter `param` from `value`; `false` for one that the type does not have.
    pub(super) fn set(
        &mut self,
        param: &str,
        value: &Value,
        path: &str,
    ) -> Result<bool, IndexError> {
        if WITHOUT_EFFECT.contains(&param) {
            return Ok(true);
        }
        let text = params::text(value);
        let flag = || {
            text.parse::<bool>().map_err(|_| {
                IndexError::illegal_argument(format!(
                    "Failed to parse value [{text}] as only [true] or [false] are allowed."
                ))
            })
        };
        match param {
            "analyzer"
            | "search_analyzer"
            | "preserve_separators"
            | "preserve_position_increments"
            | "max_input_length"
            | "max_input_len"
            | "contexts"
                if value.is_null() =>
            {
                let name = path.rsplit('.').next().unwrap_or(path);
                return Err(IndexError::mapper_parsing(format!(
                    "[{param}] on mapper [{name}] of type [completion] must not have a [null] value"
                )));
            }
            "analyzer" => self.analyzer = text,
            "search_analyzer" => self.search_analyzer = Some(text),
            "preserve_separators" => self.preserve_separators = flag()?,
            "preserve_position_increments" => self.preserve_position_increments = flag()?,
            "max_input_length" | "max_input_len" => {
                let length: i32 = text.parse().map_err(|_| IndexError::number_format(&text))?;
                let length = usize::try_from(length).ok().filter(|length| *length > 0);
                self.max_input_length = length.ok_or_else(|| {
                    let reason = format!("[max_input_length] must be > 0 but was [{text}]");
                    IndexError::illegal_argument(reason)
                })?;
            }
            "contexts" => {
                self.contexts = contexts::parse(value).map_err(|err| match err.kind {
                    ErrorKind::ParseException => IndexError::mapper_parsing(err.reason),
                    _ => err,
                })?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Takes the parameters of `added` that may change.
    pub(super) fn merge(&mut self, added: &Self) {
        self.search_analyzer.clone_from(&added.search_analyzer);
        self.max_input_length = added.max_input_length;
    }

    /// The parameters that an existing field keeps, as OpenSearch shows them when they would change.
    pub(super) fn fixed_params(&self) -> Vec<(&'static str, String)> {
        vec![
            ("analyzer", self.analyzer.clone()),
            ("preserve_separators", self.preserve_separators.to_string()),
            (
                "preserve_position_increments",
                self.preserve_position_increments.to_string(),
            ),
            ("contexts", contexts::render(&self.contexts).to_string()),
        ]
    }

    /// The field as `GET /{index}/_mapping` shows it.
    pub(super) fn render(&self) -> Value {
        let mut out = Map::new();
        out.insert("type".to_owned(), "completion".into());
        out.insert("analyzer".to_owned(), self.analyzer.clone().into());
        if self.search_name() != self.analyzer {
            out.insert("search_analyzer".to_owned(), self.search_name().into());
        }
        out.insert(
            "preserve_separators".to_owned(),
            self.preserve_separators.into(),
        );
        out.insert(
            "preserve_position_increments".to_owned(),
            self.preserve_position_increments.into(),
        );
        out.insert("max_input_length".to_owned(), self.max_input_length.into());
        if !self.contexts.is_empty() {
            out.insert("contexts".to_owned(), contexts::render(&self.contexts));
        }
        out.into()
    }
}
