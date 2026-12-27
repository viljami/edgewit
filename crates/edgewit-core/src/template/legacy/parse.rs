//! The `PUT /_template/{name}` body.

use serde_json::{Map, Value};

use super::LegacyTemplate;
use crate::{
    analysis::params,
    error::{ErrorKind, IndexError},
    json_tree,
    template::{
        body::{check_parts, check_values, flatten},
        checks::check,
    },
};

/// Parses the body for template `name`; a body without an `order` has the one given.
///
/// # Errors
///
/// OpenSearch's for an unknown key, a value of the wrong type, a bad name or pattern, and those of a create body.
pub fn parse(name: &str, body: &[u8], order: i32) -> Result<LegacyTemplate, IndexError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err(IndexError::parse("request body is required"));
    }
    let node = json_tree::parse(&String::from_utf8_lossy(body))
        .map_err(|err| IndexError::parse(format!("Failed to parse content to map: {err}")))?;
    let Some(fields) = node.fields() else {
        return Err(IndexError::parse("request body must be a JSON object"));
    };
    let mut template = LegacyTemplate {
        order,
        ..LegacyTemplate::default()
    };
    for field in fields {
        let value = field.value.to_value();
        match field.name.as_str() {
            "template" => {
                // Its name before 6.0.
                if let (Value::String(pattern), true) =
                    (value, template.parts.index_patterns.is_empty())
                {
                    template.parts.index_patterns = vec![pattern];
                }
            }
            "index_patterns" => template.parts.index_patterns = patterns(value)?,
            "order" => template.order = whole(&value)?,
            "version" => {
                let version = value.as_i64().and_then(|version| version.try_into().ok());
                template.version = Some(version.ok_or_else(|| {
                    IndexError::illegal_argument("Malformed [version] value, should be an integer")
                })?);
            }
            "settings" if !value.is_object() => {
                return Err(IndexError::illegal_argument(
                    "Malformed [settings] section, should include an inner object",
                ));
            }
            part @ ("mappings" | "aliases") if !value.is_object() => {
                return Err(IndexError::illegal_argument(format!(
                    "Malformed [{part}] section, should include an inner object"
                )));
            }
            "mappings" if value.get("_doc").is_some() => {
                return Err(IndexError::illegal_argument(
                    "The mapping definition cannot be nested under a type",
                ));
            }
            "aliases" if has_no_alias(&value) => {
                return Err(IndexError::illegal_argument("No alias is specified"));
            }
            "settings" => template.parts.settings = Some(flatten(&value)),
            "mappings" => template.parts.mappings = Some(value),
            "aliases" => template.parts.aliases = value.as_object().cloned(),
            key => {
                return Err(IndexError::parse(format!(
                    "unknown key [{key}] in the template "
                )));
            }
        }
    }
    if template.parts.index_patterns.is_empty() {
        return Err(IndexError::validation("index patterns are missing"));
    }
    check_values(&template.parts)?;
    check(name, &mut template.parts)?;
    show_aliases(&mut template);
    check_parts(&template.parts)?;
    Ok(template)
}

fn patterns(value: Value) -> Result<Vec<String>, IndexError> {
    match value {
        Value::String(one) => Ok(vec![one]),
        Value::Array(many) if !many.contains(&Value::Null) => {
            Ok(many.iter().map(params::text).collect())
        }
        _ => Err(IndexError::illegal_argument(
            "Malformed [template] value, should be a string or a list of strings",
        )),
    }
}

/// The value of `order`, a number or a text with one; 0 for `null`.
fn whole(value: &Value) -> Result<i32, IndexError> {
    if value.is_null() {
        return Ok(0);
    }
    let given = params::text(value);
    if value.is_f64() {
        return Err(IndexError::illegal_argument(format!(
            "{given} is not an integer value"
        )));
    }
    given.parse().map_err(|_| {
        IndexError::of_kind(
            ErrorKind::NumberFormatException,
            format!("For input string: \"{given}\""),
        )
    })
}

fn has_no_alias(aliases: &Value) -> bool {
    let mut each = aliases.as_object().into_iter().flat_map(Map::values);
    each.any(|alias| !alias.is_object())
}

/// Leaves out what OpenSearch does not keep of a legacy template's aliases.
fn show_aliases(template: &mut LegacyTemplate) {
    for alias in template.parts.aliases.iter_mut().flat_map(Map::values_mut) {
        if let Some(alias) = alias.as_object_mut() {
            alias.remove("is_write_index");
        }
    }
}
