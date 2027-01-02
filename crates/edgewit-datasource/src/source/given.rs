//! What a request says about a source.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{LONGEST_INDEX, OWN, RESULTS, Source, is_of_index};
use crate::Fault;

/// What a request says about a source, without anything that it does not name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Given {
    name: Option<String>,
    description: Option<String>,
    is_named: bool,
    allowed_roles: Option<Vec<String>>,
    properties: Option<BTreeMap<String, String>>,
    result_index: Option<String>,
    is_active: Option<bool>,
}

/// `value` as a text, `None` for `null`.
fn text(name: &str, value: &Value) -> Result<Option<String>, Fault> {
    match value {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text.clone())),
        Value::Number(_) | Value::Bool(_) => Ok(Some(value.to_string())),
        Value::Array(_) | Value::Object(_) => {
            Err(Fault::of_body(format!("[{name}] must be a text")))
        }
    }
}

/// Which servers Edgewit asks: those of Prometheus.
fn connector(value: &Value) -> Result<bool, Fault> {
    let Some(name) = text("connector", value)? else {
        return Ok(false);
    };
    match name.to_ascii_uppercase().as_str() {
        "PROMETHEUS" => Ok(true),
        "OPENSEARCH" | "S3GLUE" | "SECURITY_LAKE" => Err(Fault::of_body(format!(
            "Edgewit has no connector [{name}]: a data source is a [prometheus] server"
        ))),
        _ => Err(Fault::of_body(format!(
            "No DataSourceType with name {name} found"
        ))),
    }
}

impl Given {
    /// What the body `given` says.
    ///
    /// # Errors
    ///
    /// A field that no source has, and a value that is none of its field's.
    pub fn read(given: &Map<String, Value>) -> Result<Self, Fault> {
        let mut read = Self::default();
        for (name, value) in given {
            match name.as_str() {
                "name" => read.name = text(name, value)?,
                "description" => read.description = text(name, value)?,
                "connector" => read.is_named = connector(value)?,
                "allowedRoles" => {
                    let roles = value.as_array().ok_or_else(|| {
                        Fault::of_body("[allowedRoles] must be a list of the names of roles")
                    })?;
                    let roles = roles.iter().filter_map(|role| text(name, role).transpose());
                    read.allowed_roles = Some(roles.collect::<Result<_, _>>()?);
                }
                "properties" => {
                    let properties = value
                        .as_object()
                        .ok_or_else(|| Fault::of_body("[properties] must be an object of texts"))?;
                    let properties = properties.iter().filter_map(|(name, value)| {
                        let value = text(name, value).transpose()?;
                        Some(value.map(|value| (name.clone(), value)))
                    });
                    read.properties = Some(properties.collect::<Result<_, _>>()?);
                }
                "resultIndex" => read.result_index = text(name, value)?,
                "status" => {
                    let status = text(name, value)?.unwrap_or_default();
                    read.is_active = Some(match status.to_ascii_uppercase().as_str() {
                        "ACTIVE" => true,
                        "DISABLED" => false,
                        _ => {
                            return Err(Fault::of_body(format!(
                                "No DataSourceStatus with text {status} found"
                            )));
                        }
                    });
                }
                _ => return Err(Fault::of_body(format!("Unknown field: {name}"))),
            }
        }
        Ok(read)
    }

    /// The name of the source that a change is for.
    ///
    /// # Errors
    ///
    /// There is none.
    pub fn name(&self) -> Result<&str, Fault> {
        let name = self.name.as_deref();
        name.ok_or_else(|| Fault::of_body("Name is a required field."))
    }

    /// The whole source, as `to` does it: `create` or `update`.
    ///
    /// # Errors
    ///
    /// A source without a name or a connector, and a name that it cannot have.
    pub fn whole(self, to: &str) -> Result<Source, Fault> {
        let parts = [("name", self.name.is_some()), ("connector", self.is_named)];
        let missing = parts.iter().filter(|(_, is_there)| !is_there);
        let missing: Vec<&str> = missing.map(|(name, _)| *name).collect();
        if !missing.is_empty() {
            return Err(Fault::of_body(format!(
                "Datasource configuration error: {} cannot be null or empty.",
                missing.join(", ")
            )));
        }
        let name = self.name.unwrap_or_default();
        let is_first = |letter: char| letter.is_ascii_alphabetic() || matches!(letter, '@' | '*');
        let is_next =
            |letter: char| letter.is_ascii_alphanumeric() || matches!(letter, '*' | '_' | '-');
        let rest = name.trim_start_matches(is_first);
        if !name.starts_with(is_first) || !rest.chars().all(is_next) {
            return Err(Fault::of_body(format!(
                "DataSource Name: {name} contains illegal characters. Allowed characters: a-zA-Z0-9_-*@."
            )));
        }
        if let Some(index) = &self.result_index {
            check_results(index).map_err(Fault::of_body)?;
        }
        own(&name, to)?;
        Ok(Source {
            result_index: self
                .result_index
                .unwrap_or_else(|| Source::results_of(&name)),
            name,
            description: self.description.unwrap_or_default(),
            allowed_roles: self.allowed_roles.unwrap_or_default(),
            properties: self.properties.unwrap_or_default(),
            is_active: self.is_active.unwrap_or(true),
        })
    }

    /// Changes `source` to what the request names. Properties that it does not name stay, and so does the connector.
    ///
    /// # Errors
    ///
    /// An index that the results of a source cannot be in.
    pub fn change(self, source: &mut Source) -> Result<(), Fault> {
        if let Some(index) = self.result_index {
            check_results(&index).map_err(Fault::bad)?;
            source.result_index = index;
        }
        if let Some(description) = self.description {
            source.description = description;
        }
        if let Some(roles) = self.allowed_roles {
            source.allowed_roles = roles;
        }
        source
            .properties
            .extend(self.properties.unwrap_or_default());
        source.is_active = self.is_active.unwrap_or(source.is_active);
        Ok(())
    }
}

/// Refuses to `verb` the source `name` when it stands for Edgewit's own indices.
///
/// # Errors
///
/// It does.
pub fn own(name: &str, verb: &str) -> Result<(), Fault> {
    if name != OWN {
        return Ok(());
    }
    let why = format!("Validation Failed: 1: Not allowed to {verb} datasource with name : {name};");
    Err(Fault::new(400, "ActionRequestValidationException", why))
}

/// Why the results of a source cannot be kept in `index`.
fn check_results(index: &str) -> Result<(), String> {
    let mut wrong = String::new();
    if index.chars().count() > LONGEST_INDEX {
        wrong.push_str("Result index name size must contains less than 255 characters.");
    }
    if index.is_empty() || !index.chars().all(is_of_index) {
        wrong.push_str(
            "Result index name has invalid character. Valid characters are a-z, 0-9, -(hyphen) and _(underscore).",
        );
    }
    if !index.starts_with(RESULTS) {
        wrong.push_str("Result index must start with query_execution_result");
    }
    if wrong.is_empty() { Ok(()) } else { Err(wrong) }
}
