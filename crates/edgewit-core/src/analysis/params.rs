//! The settings of one analyzer, tokenizer, filter or char filter, read as OpenSearch's `Settings` reads them: every
//! value is a string or a list of strings, and a string may be a list with commas.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{files, tokenizer::is_whitespace};
use crate::{
    error::IndexError,
    painless::{self, Definition},
};

/// The settings of a component, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Params {
    settings: BTreeMap<String, Value>,
    /// Whether files count as empty: for an index that exists, whose files are gone or have changed.
    pub(super) without_files: bool,
}

impl Params {
    /// From an object in a request, such as `{"type": "length", "min": 2}`.
    #[must_use]
    pub fn new(object: &Map<String, Value>) -> Self {
        let mut params = Self::default();
        params.flatten("", object);
        params
    }

    /// Adds the settings in `object`, with `before` in front of their names.
    fn flatten(&mut self, before: &str, object: &Map<String, Value>) {
        for (name, value) in object {
            let name = format!("{before}{name}");
            match value {
                Value::Object(inner) => self.flatten(&format!("{name}."), inner),
                _ => self.insert(&name, value.clone()),
            }
        }
    }

    /// None yet, of a component of an index.
    pub(super) fn of_index(without_files: bool) -> Self {
        Self {
            without_files,
            ..Self::default()
        }
    }

    pub(crate) fn insert(&mut self, name: &str, value: Value) {
        self.settings.insert(name.to_owned(), value);
    }

    pub(crate) fn remove(&mut self, name: &str) {
        self.settings.remove(name);
    }

    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.settings.contains_key(name)
    }

    /// The script that the settings under `name` define.
    ///
    /// # Errors
    ///
    /// Those of [`of_settings`](painless::of_settings).
    pub(super) fn script(&self, name: &str) -> Result<Definition, IndexError> {
        let settings = self.settings.iter();
        painless::of_settings(
            name,
            settings.map(|(key, value)| (key.as_str(), value.clone())),
        )
    }

    #[must_use]
    pub fn string(&self, name: &str) -> Option<String> {
        self.settings
            .get(name)
            .filter(|value| !value.is_null())
            .map(text)
    }

    /// A list, or a string with commas; `None` for an empty string.
    #[must_use]
    pub fn list(&self, name: &str) -> Option<Vec<String>> {
        Some(match self.settings.get(name)? {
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

    /// The lines of the words or rules `name`, numbered from 1, without the comments, which start with `#`. A rule for
    /// `#` itself, such as `# => ALPHA`, is none. They are those of the file that `{name}_path` names, or else the list's.
    ///
    /// # Errors
    ///
    /// Those of [`files::read`] and [`files::text`].
    pub fn lines(&self, name: &str) -> Result<Option<Vec<(usize, String)>>, IndexError> {
        let path = format!("{name}_path");
        let words = match self.file(&path, &path)? {
            Some(bytes) => Some(words(&files::text(&path, bytes)?)),
            None => self.list(name),
        };
        Ok(words.map(|words| without_comments(words).collect()))
    }

    /// The file that the setting `name` names; errors call the setting `shown`.
    ///
    /// # Errors
    ///
    /// Those of [`files::read`].
    pub fn file(&self, name: &str, shown: &str) -> Result<Option<Vec<u8>>, IndexError> {
        let path = self.string(name);
        path.map(|path| {
            if self.without_files {
                Ok(Vec::new())
            } else {
                files::read(shown, &path)
            }
        })
        .transpose()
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

/// The `lines` that are no comment, numbered from 1.
fn without_comments(lines: Vec<String>) -> impl Iterator<Item = (usize, String)> {
    let is_comment = |line: &str| {
        line.strip_prefix('#')
            .is_some_and(|rest| !rest.trim_start().starts_with("=>"))
    };
    let lines = (1..).zip(lines);
    lines.filter(move |(_, line)| !is_comment(line))
}

/// The lines of a file that are not blank, without the spaces around them.
fn words(text: &str) -> Vec<String> {
    let is_blank = |line: &str| line.chars().all(is_whitespace);
    files::lines(text)
        .filter(|line| !is_blank(line))
        .map(|line| line.trim_matches(|c| c <= ' ').to_owned())
        .collect()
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
