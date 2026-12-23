//! The settings of one analyzer, tokenizer, filter or char filter, read as OpenSearch's `Settings` reads them: every
//! value is a string or a list of strings, and a string may be a list with commas.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::error::IndexError;

/// The settings of a component, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Params(BTreeMap<String, Value>);

impl Params {
    /// From an object in a request, such as `{"type": "length", "min": 2}`.
    #[must_use]
    pub fn new(object: &Map<String, Value>) -> Self {
        Self(
            object
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
        )
    }

    pub(crate) fn insert(&mut self, name: &str, value: Value) {
        self.0.insert(name.to_owned(), value);
    }

    pub(crate) fn remove(&mut self, name: &str) {
        self.0.remove(name);
    }

    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    #[must_use]
    pub fn string(&self, name: &str) -> Option<String> {
        self.0.get(name).filter(|value| !value.is_null()).map(text)
    }

    /// A list, or a string with commas; `None` for an empty string.
    #[must_use]
    pub fn list(&self, name: &str) -> Option<Vec<String>> {
        Some(match self.0.get(name)? {
            Value::Null => return None,
            Value::String(text) if text.is_empty() => return None,
            Value::Array(items) => items.iter().map(text).collect(),
            other => text(other)
                .split(',')
                .map(|item| item.trim().to_owned())
                .filter(|item| !item.is_empty())
                .collect(),
        })
    }

    /// The lines of a list of words or rules, numbered from 1, without the comments, which start with `#`. A rule for `#`
    /// itself, such as `# => ALPHA`, is none.
    #[must_use]
    pub fn lines(&self, name: &str) -> Option<Vec<(usize, String)>> {
        let is_comment = |line: &str| {
            line.strip_prefix('#')
                .is_some_and(|rest| !rest.trim_start().starts_with("=>"))
        };
        let lines = self.list(name)?.into_iter().zip(1..);
        Some(
            lines
                .filter(|(line, _)| !is_comment(line))
                .map(|(line, number)| (number, line))
                .collect(),
        )
    }

    /// # Errors
    ///
    /// OpenSearch's `settings_exception` for a value that is no Java `int`.
    pub fn int(&self, name: &str) -> Result<Option<i32>, IndexError> {
        self.string(name)
            .map(|text| {
                text.parse().map_err(|_| {
                    IndexError::settings(format!(
                        "Failed to parse int setting [{name}] with value [{text}]"
                    ))
                    .with_caused_by(IndexError::number_format(&text))
                })
            })
            .transpose()
    }

    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a value that is not `true` or `false`.
    pub fn flag(&self, name: &str, default: bool) -> Result<bool, IndexError> {
        match self.string(name).as_deref() {
            None => Ok(default),
            Some("true") => Ok(true),
            Some("false") => Ok(false),
            Some(other) => Err(IndexError::illegal_argument(format!(
                "Failed to parse value [{other}] as only [true] or [false] are allowed."
            ))),
        }
    }

    /// Refuses the settings in `names`, which OpenSearch reads and Edgewit does not.
    ///
    /// # Errors
    ///
    /// Edgewit's `illegal_argument_exception` naming the setting.
    pub fn refuse(&self, names: &[&str]) -> Result<(), IndexError> {
        match names.iter().find(|name| self.has(name)) {
            Some(name) => Err(not_supported(
                &format!("[{name}]"),
                "see the compatibility page",
            )),
            None => Ok(()),
        }
    }
}

/// A setting's value as OpenSearch's flat settings hold it: a string.
#[must_use]
pub fn text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

#[must_use]
pub fn not_supported(what: &str, hint: &str) -> IndexError {
    IndexError::illegal_argument(format!("{what} is not supported by Edgewit: {hint}"))
}
