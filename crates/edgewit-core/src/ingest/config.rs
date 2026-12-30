//! A processor's options, read the way OpenSearch's `ConfigurationUtils` reads them: each option is taken out of the
//! map, and what is left at the end is refused. Errors are `parse_exception`s that name the processor type, its tag
//! and the option.

use serde_json::{Map, Value};

use super::{
    java,
    mustache::{Template, ValueSource},
};
use crate::error::{ErrorKind, IndexError};

/// The options of one processor.
#[derive(Debug)]
pub struct Config {
    kind: String,
    tag: Option<String>,
    map: Map<String, Value>,
}

impl Config {
    /// The options `map` of a processor of type `kind` tagged `tag`.
    #[must_use]
    pub fn new(kind: &str, tag: Option<String>, map: Map<String, Value>) -> Self {
        Self {
            kind: kind.to_owned(),
            tag,
            map,
        }
    }

    /// The processor's type.
    #[must_use]
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// The processor's `tag`.
    #[must_use]
    pub fn tag(&self) -> Option<&str> {
        self.tag.as_deref()
    }

    /// A `parse_exception` about the option `property`, or the processor as a whole.
    #[must_use]
    pub fn error(&self, property: Option<&str>, reason: impl Into<String>) -> IndexError {
        let mut error = IndexError::parse(reason).with_metadata("processor_type", &self.kind);
        if let Some(tag) = &self.tag {
            error = error.with_metadata("processor_tag", tag);
        }
        if let Some(property) = property {
            error = error.with_metadata("property_name", property);
        }
        error
    }

    /// `error` with the processor's type and tag, as OpenSearch adds them to a failure it wraps while parsing.
    #[must_use]
    pub fn wrap(&self, error: IndexError) -> IndexError {
        let mut error = error.with_metadata("processor_type", &self.kind);
        if let Some(tag) = &self.tag {
            error = error.with_metadata("processor_tag", tag);
        }
        error
    }

    /// The error for a refusal of the processor itself, `reason`, which OpenSearch wraps as one that it did not expect.
    #[must_use]
    pub fn failure(&self, reason: &str) -> IndexError {
        let error = IndexError::of(
            ErrorKind::Exception,
            format!("java.lang.IllegalArgumentException: {reason}"),
        );
        self.wrap(error.with_caused_by(IndexError::illegal_argument(reason)))
    }

    /// `error` as the cause of a refusal that OpenSearch did not expect.
    #[must_use]
    pub fn unexpected(&self, error: IndexError) -> IndexError {
        let told = error.told().unwrap_or_else(|| error.reason.clone());
        let outer = IndexError::of(ErrorKind::Exception, told);
        self.wrap(outer.with_caused_by(error))
    }

    /// Takes every option that nobody took.
    pub fn rest(&mut self) -> Map<String, Value> {
        std::mem::take(&mut self.map)
    }

    fn missing(&self, name: &str) -> IndexError {
        self.error(Some(name), format!("[{name}] required property is missing"))
    }

    fn wrong(&self, name: &str, what: &str, value: &Value) -> IndexError {
        self.error(
            Some(name),
            format!(
                "[{name}] property isn't {what}, but of type [{}]",
                java::type_name(value)
            ),
        )
    }

    /// Takes the option `name` out, `None` when it is missing or `null`.
    pub fn take(&mut self, name: &str) -> Option<Value> {
        self.map.remove(name).filter(|value| !value.is_null())
    }

    /// The required string option `name`.
    ///
    /// # Errors
    ///
    /// A missing option, or one that is not a string.
    pub fn string(&mut self, name: &str) -> Result<String, IndexError> {
        self.opt_string(name)?.ok_or_else(|| self.missing(name))
    }

    /// The string option `name`.
    ///
    /// # Errors
    ///
    /// An option that is not a string.
    pub fn opt_string(&mut self, name: &str) -> Result<Option<String>, IndexError> {
        match self.take(name) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(other) => Err(self.wrong(name, "a string", &other)),
        }
    }

    /// The boolean option `name`, `default` when missing.
    ///
    /// # Errors
    ///
    /// An option that is not a boolean.
    pub fn boolean(&mut self, name: &str, default: bool) -> Result<bool, IndexError> {
        match self.take(name) {
            None => Ok(default),
            Some(Value::Bool(flag)) => Ok(flag),
            Some(other) => Err(self.wrong(name, "a boolean", &other)),
        }
    }

    /// The required option `name`, of any type.
    ///
    /// # Errors
    ///
    /// A missing option.
    pub fn value(&mut self, name: &str) -> Result<Value, IndexError> {
        self.take(name).ok_or_else(|| self.missing(name))
    }

    /// The required option `name` as a template.
    ///
    /// # Errors
    ///
    /// A missing option, one that is not a string, or a template Edgewit cannot read.
    pub fn template(&mut self, name: &str) -> Result<Template, IndexError> {
        let text = self.string(name)?;
        self.compile(name, &text)
    }

    /// The option `name` as a template, if given.
    ///
    /// # Errors
    ///
    /// An option that is not a string, or a template Edgewit cannot read.
    pub fn opt_template(&mut self, name: &str) -> Result<Option<Template>, IndexError> {
        self.opt_string(name)?
            .map(|text| self.compile(name, &text))
            .transpose()
    }

    /// The required option `name` as a value whose strings are templates.
    ///
    /// # Errors
    ///
    /// A missing option, or a template Edgewit cannot read.
    pub fn value_source(&mut self, name: &str) -> Result<ValueSource, IndexError> {
        let value = self.value(name)?;
        ValueSource::parse(&value).map_err(|error| self.error(Some(name), error.reason))
    }

    /// The option `name` as a string or a list of strings.
    ///
    /// # Errors
    ///
    /// A missing option, or one of another type.
    pub fn strings(&mut self, name: &str) -> Result<Vec<String>, IndexError> {
        match self.value(name)? {
            Value::String(text) => Ok(vec![text]),
            Value::Array(items) => items
                .into_iter()
                .map(|item| match item {
                    Value::String(text) => Ok(text),
                    other => Err(self.wrong(name, "a string", &other)),
                })
                .collect(),
            other => Err(self.wrong(name, "a list", &other)),
        }
    }

    /// The option `name` as a list of strings, if given.
    ///
    /// # Errors
    ///
    /// An option of another type.
    pub fn opt_list(&mut self, name: &str) -> Result<Option<Vec<String>>, IndexError> {
        match self.take(name) {
            None => Ok(None),
            Some(Value::Array(items)) => items
                .into_iter()
                .map(|item| match item {
                    Value::String(text) => Ok(text),
                    other => Err(self.wrong(name, "a string", &other)),
                })
                .collect::<Result<_, _>>()
                .map(Some),
            Some(other) => Err(self.wrong(name, "a list", &other)),
        }
    }

    /// The required option `name` as a list of strings.
    ///
    /// # Errors
    ///
    /// A missing option, or one of another type.
    pub fn list(&mut self, name: &str) -> Result<Vec<String>, IndexError> {
        if self.map.get(name).is_none_or(Value::is_null) {
            return Err(self.missing(name));
        }
        Ok(self.opt_list(name)?.unwrap_or_default())
    }

    /// The option `name` as a map of strings, if given.
    ///
    /// # Errors
    ///
    /// An option that is not a map.
    pub fn opt_map(&mut self, name: &str) -> Result<Option<Map<String, Value>>, IndexError> {
        match self.take(name) {
            None => Ok(None),
            Some(Value::Object(map)) => Ok(Some(map)),
            Some(other) => Err(self.wrong(name, "a map", &other)),
        }
    }

    /// The required option `name` as a map of strings.
    ///
    /// # Errors
    ///
    /// A missing option, or one that is not a map.
    pub fn map(&mut self, name: &str) -> Result<Map<String, Value>, IndexError> {
        self.opt_map(name)?.ok_or_else(|| self.missing(name))
    }

    /// The option `name` as Java's `Integer.parseInt` reads its text, `default` when it is missing.
    ///
    /// # Errors
    ///
    /// OpenSearch's `property cannot be converted to an int [x]`.
    pub fn int(&mut self, name: &str, default: i32) -> Result<i32, IndexError> {
        let Some(value) = self.take(name) else {
            return Ok(default);
        };
        let text = java::to_string(&value);
        text.parse().map_err(|_| {
            self.error(
                Some(name),
                format!("[{name}] property cannot be converted to an int [{text}]"),
            )
        })
    }

    fn compile(&self, name: &str, text: &str) -> Result<Template, IndexError> {
        Template::parse(text).map_err(|error| self.error(Some(name), error.reason))
    }

    /// The names of the options nobody took, in order.
    #[must_use]
    pub fn left(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.map.keys().map(String::as_str).collect();
        names.sort_unstable();
        names
    }

    /// Refuses the options nobody took.
    ///
    /// # Errors
    ///
    /// OpenSearch's `processor [x] doesn't support one or more provided configuration parameters [a, b]`.
    pub fn finish(self) -> Result<(), IndexError> {
        let names = self.left();
        if names.is_empty() {
            return Ok(());
        }
        Err(self.error(
            None,
            format!(
                "processor [{}] doesn't support one or more provided configuration parameters [{}]",
                self.kind,
                names.join(", ")
            ),
        ))
    }
}

#[cfg(test)]
mod tests;
