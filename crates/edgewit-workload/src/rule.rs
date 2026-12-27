//! What a rule is: searches of these indices, or of these users and roles, belong to a group.

use std::collections::{BTreeMap, BTreeSet};

use edgewit_core::error::{ErrorKind, IndexError};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The only feature that rules are for, and the key of the group in a rule.
pub const FEATURE: &str = "workload_group";

/// The most values of an attribute, the most characters of one, and those of a description.
pub(crate) const MOST_VALUES: usize = 10;
pub(crate) const MOST_CHARACTERS: usize = 100;
const LONGEST_DESCRIPTION: usize = 256;

/// What a rule looks at, the weightier first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Attribute {
    /// Who searches: `username|bob` or `role|readers`.
    Principal,
    /// The names of indices in the request.
    IndexPattern,
}

/// The parts of `principal`.
const PRINCIPALS: [&str; 2] = ["role", "username"];

impl Attribute {
    pub const ALL: [Self; 2] = [Self::Principal, Self::IndexPattern];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Principal => "principal",
            Self::IndexPattern => "index_pattern",
        }
    }

    fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|attribute| attribute.name() == name)
    }

    /// The values in `value`.
    fn read(self, value: &Value) -> Result<BTreeSet<String>, IndexError> {
        if self == Self::IndexPattern {
            return self.list(value);
        }
        let Value::Object(parts) = value else {
            return Err(self.unexpected("START_OBJECT", value));
        };
        let mut values = BTreeSet::new();
        for (part, listed) in parts {
            if !PRINCIPALS.contains(&part.as_str()) {
                let allowed = PRINCIPALS.join(", ");
                return Err(unparsed(format!(
                    "Invalid field: {part}. Allowed fields are: {allowed}"
                )));
            }
            let listed = self.list(listed)?;
            values.extend(listed.iter().map(|value| format!("{part}|{value}")));
        }
        Ok(values)
    }

    fn list(self, value: &Value) -> Result<BTreeSet<String>, IndexError> {
        let Value::Array(values) = value else {
            return Err(self.unexpected("START_ARRAY", value));
        };
        let text = |value: &Value| match value {
            Value::String(text) => Ok(text.clone()),
            other => Err(unparsed(format!(
                "Unexpected token in array: {}",
                token(other)
            ))),
        };
        values.iter().map(text).collect()
    }

    fn unexpected(self, expected: &str, found: &Value) -> IndexError {
        unparsed(format!(
            "Expected {expected} token for {} attribute but got {}",
            self.name(),
            token(found)
        ))
    }
}

/// OpenSearch's name for how `value` starts.
const fn token(value: &Value) -> &'static str {
    match value {
        Value::Null => "VALUE_NULL",
        Value::Bool(_) => "VALUE_BOOLEAN",
        Value::Number(_) => "VALUE_NUMBER",
        Value::String(_) => "VALUE_STRING",
        Value::Array(_) => "START_ARRAY",
        Value::Object(_) => "START_OBJECT",
    }
}

fn unparsed(reason: String) -> IndexError {
    IndexError::of(ErrorKind::XContentParseException, reason)
}

/// The values of each attribute that a rule has.
pub type Attributes = BTreeMap<Attribute, BTreeSet<String>>;

/// What the body of a request says about a rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    pub description: Option<String>,
    pub attributes: Attributes,
    pub group: Option<String>,
}

impl Asked {
    /// Reads `body`. A single value under an unknown name counts for nothing.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for a body that is no object, for an attribute that rules do not have, and for one of another shape.
    pub fn read(body: &Value) -> Result<Self, IndexError> {
        let Some(fields) = body.as_object() else {
            return Err(unparsed(
                "Expected START_OBJECT token but found [null]".to_owned(),
            ));
        };
        let mut asked = Self::default();
        for (key, value) in fields {
            let text = match value {
                Value::Null => continue,
                Value::Array(_) | Value::Object(_) => {
                    let attribute = Attribute::named(key).ok_or_else(|| {
                        unparsed(format!(
                            "{key} is not a valid attribute within the {FEATURE} feature."
                        ))
                    })?;
                    asked.attributes.insert(attribute, attribute.read(value)?);
                    continue;
                }
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            match key.as_str() {
                "description" => asked.description = Some(text),
                FEATURE => asked.group = Some(text),
                _ => {}
            }
        }
        Ok(asked)
    }
}

/// A rule: a search that has one of the values of each attribute belongs to the group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    pub description: String,
    pub attributes: Attributes,
    /// The id of the group.
    pub group: String,
    pub updated_at: String,
}

impl Rule {
    /// The rule that `asked` describes, made `now`. Its id follows from what it says, as in OpenSearch.
    ///
    /// # Errors
    ///
    /// OpenSearch's 500 when something is missing.
    pub fn new(asked: Asked, now: String) -> Result<Self, IndexError> {
        let (Some(description), Some(group)) = (asked.description, asked.group) else {
            return Err(IndexError::of(
                ErrorKind::IllegalStateException,
                "Cannot compute ID: required fields are missing.",
            ));
        };
        let attributes = asked.attributes;
        Ok(Self {
            id: id(&description, &attributes, &group),
            description,
            attributes,
            group,
            updated_at: now,
        })
    }

    /// The rule after the changes of `asked`, made `now`.
    #[must_use]
    pub fn changed(&self, asked: Asked, now: String) -> Self {
        let mut attributes = self.attributes.clone();
        attributes.extend(asked.attributes);
        Self {
            id: self.id.clone(),
            description: asked
                .description
                .unwrap_or_else(|| self.description.clone()),
            attributes,
            group: asked.group.unwrap_or_else(|| self.group.clone()),
            updated_at: now,
        }
    }

    /// Refuses a rule that cannot be. `is_known` tells whether there is a group with an id.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400, which lists everything that is wrong.
    pub fn check(&self, is_known: impl Fn(&str) -> bool) -> Result<(), IndexError> {
        let mut wrong = Vec::new();
        if self.description.is_empty() {
            wrong.push("Rule description can't be null or empty".to_owned());
        } else if self.description.chars().count() > LONGEST_DESCRIPTION {
            wrong.push(format!(
                "Rule description cannot exceed {LONGEST_DESCRIPTION} characters."
            ));
        }
        if self.group.is_empty() {
            wrong.push("Rule featureValue can't be null or empty".to_owned());
        }
        if !is_known(&self.group) {
            wrong.push(format!("{} is not a valid workload group id.", self.group));
        }
        if self.attributes.is_empty() {
            wrong.push("Rule should have at least 1 attribute requirement".to_owned());
        }
        for (attribute, values) in &self.attributes {
            wrong.extend(wrong_values(*attribute, values));
        }
        if wrong.is_empty() {
            return Ok(());
        }
        let listed: Vec<String> = (1..)
            .zip(wrong)
            .map(|(number, wrong)| format!("{number}: {wrong};"))
            .collect();
        let cause = format!("Validation Failed: {}", listed.concat());
        let reason = format!("org.opensearch.common.ValidationException: {cause}");
        let cause = IndexError::of(ErrorKind::ValidationException, cause);
        Err(IndexError::illegal_argument(reason).with_caused_by(cause))
    }

    /// Whether a search could have a value of each attribute from both rules.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        self.attributes.len() == other.attributes.len()
            && self.attributes.iter().all(|(attribute, values)| {
                let others = other.attributes.get(attribute);
                others.is_some_and(|others| !values.is_disjoint(others))
            })
    }

    /// The rule as an answer shows it.
    #[must_use]
    pub fn shown(&self) -> Value {
        let mut shown = Map::new();
        shown.insert("id".to_owned(), json!(self.id));
        shown.insert("description".to_owned(), json!(self.description));
        shown.insert(FEATURE.to_owned(), json!(self.group));
        shown.insert("updated_at".to_owned(), json!(self.updated_at));
        for (attribute, values) in &self.attributes {
            let values = match attribute {
                Attribute::IndexPattern => json!(values),
                Attribute::Principal => {
                    let mut parts: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
                    for (part, value) in values.iter().filter_map(|value| value.split_once('|')) {
                        parts.entry(part).or_default().push(value);
                    }
                    json!(parts)
                }
            };
            shown.insert(attribute.name().to_owned(), values);
        }
        Value::Object(shown)
    }
}

/// What is wrong with the `values` of `attribute`.
fn wrong_values(attribute: Attribute, values: &BTreeSet<String>) -> Vec<String> {
    let mut wrong = Vec::new();
    let name = attribute.name();
    if values.is_empty() {
        wrong.push(format!("Attribute values for {name} cannot be empty."));
    }
    if values.len() > MOST_VALUES {
        wrong.push(format!(
            "Each attribute can only have a maximum of {MOST_VALUES} values. The input attribute {name} has length {}, \
             which exceeds this limit.",
            values.len()
        ));
    }
    for value in values {
        if value.is_empty() || value.chars().count() > MOST_CHARACTERS {
            wrong.push(format!(
                "Attribute value [{value}] is invalid (empty or exceeds {MOST_CHARACTERS} characters)"
            ));
        }
        if value.strip_suffix('*').unwrap_or(value).contains('*') {
            wrong.push(format!(
                "Attribute value [{value}] is invalid (only one '*' is allowed and it must appear at the end)"
            ));
        }
    }
    wrong
}

/// The id of a rule: Java's name-based UUID of its text.
fn id(description: &str, attributes: &Attributes, group: &str) -> String {
    let shown = |(attribute, values): (&Attribute, &BTreeSet<String>)| {
        let values: Vec<&str> = values.iter().map(String::as_str).collect();
        let name = attribute.name().to_ascii_uppercase();
        format!("{name}=[{}]", values.join(", "))
    };
    let attributes: Vec<String> = attributes.iter().map(shown).collect();
    let text = format!(
        "{description}|{FEATURE}|{{{}}}|{group}",
        attributes.join(", ")
    );
    let mut bytes: [u8; 16] = Md5::digest(text).into();
    bytes[6] = bytes[6] & 0x0f | 0x30;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex = format!("{:032x}", u128::from_be_bytes(bytes));
    [
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..],
    ]
    .join("-")
}

#[cfg(test)]
mod tests;
