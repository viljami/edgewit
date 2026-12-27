//! A feature: a question about how well a document fits a search, whose answer is a score.

use serde_json::{Value, json};

use crate::{Refusal, expression::Expression, fields::Fields};

/// What the type of a feature is called.
pub const TYPE: &str = "feature";

/// The language of a feature whose template is a query.
pub const MUSTACHE: &str = "mustache";
/// The language of a feature that is calculated from the ones before it.
pub const DERIVED: &str = "derived_expression";
/// The language of a feature that runs a script.
const SCRIPT: &str = "script_feature";

/// A feature as it is stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Feature {
    pub name: String,
    /// The parameters that a search has to give.
    pub params: Vec<String>,
    pub language: String,
    /// A text, or a query as JSON.
    pub template: Value,
}

impl Feature {
    /// Reads `body`. Without a name there, it is `name`.
    ///
    /// # Errors
    ///
    /// A field is missing, unknown or not what it should be.
    pub fn parse(body: &Value, name: Option<&str>) -> Result<Self, Refusal> {
        let known = ["name", "params", "template_language", "template"];
        let fields = Fields::of(TYPE, body, &known)?;
        let name = resolve(&fields, name)?;
        let template = match fields.get("template") {
            None => return Err(Refusal::parsing("Field [template] is mandatory")),
            Some(template @ (Value::String(_) | Value::Object(_))) => template.clone(),
            Some(other) => return Err(fields.wrong("template", other)),
        };
        Ok(Self {
            name,
            params: fields.texts("params")?.unwrap_or_default(),
            language: fields
                .text("template_language")?
                .unwrap_or_else(|| MUSTACHE.to_owned()),
            template,
        })
    }

    #[must_use]
    pub fn render(&self) -> Value {
        json!({
            "name": self.name, "params": self.params, "template_language": self.language, "template": self.template
        })
    }

    /// The template as a text.
    #[must_use]
    pub fn text(&self) -> String {
        match &self.template {
            Value::String(text) => text.clone(),
            query => query.to_string(),
        }
    }

    /// The expression of a derived feature; `None` for another one.
    ///
    /// # Errors
    ///
    /// The expression cannot be read, or the feature is in a language that Edgewit does not have.
    pub fn expression(&self) -> Result<Option<Expression>, Refusal> {
        match self.language.as_str() {
            MUSTACHE => Ok(None),
            DERIVED => Expression::parse(&self.text()).map(Some),
            language => {
                let known = format!("[{MUSTACHE}] and [{DERIVED}]");
                let reason = if language == SCRIPT {
                    format!(
                        "Feature [{}] is a script, which Edgewit does not run: it knows {known}",
                        self.name
                    )
                } else {
                    format!(
                        "Feature [{}] has the template language [{language}]: Edgewit knows {known}",
                        self.name
                    )
                };
                Err(Refusal::bad(reason))
            }
        }
    }

    /// Checks that `params` has what the feature asks for.
    ///
    /// # Errors
    ///
    /// Names those that are missing.
    pub fn check_params(&self, params: &Value) -> Result<(), Refusal> {
        let missing = self.params.iter().filter(|name| params.get(name).is_none());
        let missing: Vec<&str> = missing.map(String::as_str).collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(Refusal::bad(format!(
            "Missing required param(s): [{}]",
            missing.join(",")
        )))
    }
}

/// The name in `fields`, which has to be `name` when there is one.
pub(crate) fn resolve(fields: &Fields, name: Option<&str>) -> Result<String, Refusal> {
    match (fields.text("name")?, name) {
        (None, None) => Err(Refusal::parsing("Field [name] is mandatory")),
        (None, Some(name)) => Ok(name.to_owned()),
        (Some(own), Some(name)) if own != name => Err(Refusal::parsing(format!(
            "Invalid [name], expected [{name}] but got [{own}]"
        ))),
        (Some(own), _) => Ok(own),
    }
}

#[cfg(test)]
mod tests;
