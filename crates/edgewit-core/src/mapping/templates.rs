//! Dynamic templates (ADR 0078): rules that map a new field by its name, path or detected type, checked in order;
//! the first that matches maps the field with its `mapping`, where `{name}` and `{dynamic_type}` are replaced.
//! Parsed, refused and shown as OpenSearch's `DynamicTemplate` does.
//! <https://docs.opensearch.org/3.10/mappings/dynamic-templates/>

use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{catalog::glob_matches, error::IndexError};

/// The detected types `match_mapping_type` may name.
const MATCH_TYPES: [&str; 8] = [
    "object",
    "string",
    "long",
    "double",
    "boolean",
    "date",
    "binary",
    "knn_vector",
];

/// One named template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicTemplate {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_match: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_unmatch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "match")]
    pub match_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unmatch: Option<String>,
    /// The detected type, or `None` for any (`*`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_mapping_type: Option<String>,
    /// Whether the patterns are regular expressions (`match_pattern: regex`) rather than `*` wildcards.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub regex: bool,
    pub mapping: Map<String, Value>,
}

static EMPTY: String = String::new();

/// Parses `dynamic_templates`: an array of objects with one named template each.
///
/// # Errors
///
/// OpenSearch's `mapper_parsing_exception` or `illegal_argument_exception`, with its messages.
pub(super) fn parse(value: &Value) -> Result<Vec<DynamicTemplate>, IndexError> {
    let items = value.as_array().ok_or_else(|| {
        IndexError::mapper_parsing(
            "Dynamic template syntax error. An array of named objects is expected.",
        )
    })?;
    items
        .iter()
        .map(|item| match item.as_object() {
            Some(named) if named.len() == 1 => {
                let (name, conf) = named.iter().next().unwrap_or((&EMPTY, &Value::Null));
                DynamicTemplate::parse(name, conf)
            }
            _ => Err(IndexError::mapper_parsing(
                "A dynamic template must be defined with a name",
            )),
        })
        .collect()
}

impl DynamicTemplate {
    fn parse(name: &str, conf: &Value) -> Result<Self, IndexError> {
        let text = |value: &Value| {
            value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned)
        };
        let mut template = Self {
            name: name.to_owned(),
            path_match: None,
            path_unmatch: None,
            match_name: None,
            unmatch: None,
            match_mapping_type: None,
            regex: false,
            mapping: Map::new(),
        };
        let mut mapping = None;
        let mut match_type = None;
        let mut pattern = "simple".to_owned();
        let empty = Map::new();
        for (key, value) in conf.as_object().unwrap_or(&empty) {
            match key.as_str() {
                "match" => template.match_name = Some(text(value)),
                "path_match" => template.path_match = Some(text(value)),
                "unmatch" => template.unmatch = Some(text(value)),
                "path_unmatch" => template.path_unmatch = Some(text(value)),
                "match_mapping_type" => match_type = Some(text(value)),
                "match_pattern" => pattern = text(value),
                "mapping" => mapping = value.as_object().cloned(),
                _ => {
                    return Err(IndexError::illegal_argument(format!(
                        "Illegal dynamic template parameter: [{key}]"
                    )));
                }
            }
        }
        if template.match_name.is_none() && template.path_match.is_none() && match_type.is_none() {
            return Err(IndexError::mapper_parsing(format!(
                "template must have match, path_match or match_mapping_type set {}",
                java_map(conf)
            )));
        }
        template.mapping =
            mapping.ok_or_else(|| IndexError::mapper_parsing("template must have mapping set"))?;
        if let Some(kind) = match_type.filter(|kind| kind != "*") {
            if !MATCH_TYPES.contains(&kind.as_str()) {
                return Err(IndexError::illegal_argument(format!(
                    "No field type matched on [{kind}], possible values are [{}]",
                    MATCH_TYPES.join(", ")
                )));
            }
            template.match_mapping_type = Some(kind);
        }
        template.regex = match pattern.as_str() {
            "simple" => false,
            "regex" => true,
            other => {
                return Err(IndexError::illegal_argument(format!(
                    "No matching pattern matched on [{other}]"
                )));
            }
        };
        for pattern in template.patterns().into_iter().flatten() {
            if template.regex && regex(pattern).is_none() {
                return Err(IndexError::illegal_argument(format!(
                    "Pattern [{pattern}] of type [regex] is invalid. Cannot create dynamic template [{name}]."
                )));
            }
        }
        Ok(template)
    }

    fn patterns(&self) -> [Option<&String>; 4] {
        [
            self.path_match.as_ref(),
            self.match_name.as_ref(),
            self.path_unmatch.as_ref(),
            self.unmatch.as_ref(),
        ]
    }

    /// The template as OpenSearch shows it: `match_mapping_type: "*"` only when nothing else selects fields, and
    /// `match_pattern` only when it is `regex`.
    #[must_use]
    pub fn render(&self) -> Value {
        let mut conf = Map::new();
        let fields = [
            ("match", &self.match_name),
            ("path_match", &self.path_match),
            ("unmatch", &self.unmatch),
            ("path_unmatch", &self.path_unmatch),
        ];
        for (key, value) in fields {
            if let Some(value) = value {
                conf.insert(key.to_owned(), value.clone().into());
            }
        }
        match &self.match_mapping_type {
            Some(kind) => {
                conf.insert("match_mapping_type".to_owned(), kind.clone().into());
            }
            None if self.match_name.is_none() && self.path_match.is_none() => {
                conf.insert("match_mapping_type".to_owned(), "*".into());
            }
            None => {}
        }
        if self.regex {
            conf.insert("match_pattern".to_owned(), "regex".into());
        }
        conf.insert("mapping".to_owned(), Value::Object(self.mapping.clone()));
        let mut named = Map::new();
        named.insert(self.name.clone(), conf.into());
        named.into()
    }

    /// Whether the template maps the new field `name` at `path` whose detected type is `kind`.
    #[must_use]
    pub fn matches(&self, path: &str, name: &str, kind: &str) -> bool {
        let hit = |pattern: &Option<String>, text: &str| {
            pattern.as_deref().map(|pattern| {
                if self.regex {
                    regex(pattern).is_some_and(|regex| regex.is_match(text).unwrap_or(false))
                } else {
                    glob_matches(pattern, text)
                }
            })
        };
        hit(&self.path_match, path) != Some(false)
            && hit(&self.match_name, name) != Some(false)
            && hit(&self.path_unmatch, path) != Some(true)
            && hit(&self.unmatch, name) != Some(true)
            && self
                .match_mapping_type
                .as_ref()
                .is_none_or(|wanted| wanted == kind)
    }

    /// The template's `mapping` for the field `name`, with `{name}` and `{dynamic_type}` (and `{dynamicType}`)
    /// replaced in keys and strings, and `type` set to `dynamic_type` when it gives none.
    #[must_use]
    pub fn mapping_for(&self, name: &str, dynamic_type: &str) -> Map<String, Value> {
        let Value::Object(mut mapping) =
            substitute(&Value::Object(self.mapping.clone()), name, dynamic_type)
        else {
            return Map::new();
        };
        mapping.entry("type").or_insert_with(|| dynamic_type.into());
        mapping
    }
}

/// A Java regular expression that must match the whole text, as `String.matches` does.
fn regex(pattern: &str) -> Option<Regex> {
    Regex::new(&format!("^(?:{pattern})$")).ok()
}

fn substitute(value: &Value, name: &str, dynamic_type: &str) -> Value {
    let replace = |text: &str| {
        text.replace("{name}", name)
            .replace("{dynamic_type}", dynamic_type)
            .replace("{dynamicType}", dynamic_type)
    };
    match value {
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| (replace(key), substitute(value, name, dynamic_type)))
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(items) => items
            .iter()
            .map(|item| substitute(item, name, dynamic_type))
            .collect(),
        Value::String(text) => replace(text).into(),
        other => other.clone(),
    }
}

/// A JSON object as Java's `Map.toString` writes a `HashMap`: `{unmatch=b, mapping={type=keyword}}`, its keys in
/// the order of their hash buckets.
fn java_map(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            let buckets = (map.len() * 4 / 3 + 1).next_power_of_two().max(16);
            keys.sort_by_key(|key| bucket(key, buckets));
            let entries: Vec<String> = keys
                .into_iter()
                .map(|key| format!("{key}={}", java_map(&map[key])))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
        Value::Array(items) => {
            let entries: Vec<String> = items.iter().map(java_map).collect();
            format!("[{}]", entries.join(", "))
        }
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The bucket of a `HashMap` with `buckets` buckets that Java puts `key` in: `String.hashCode`, spread as
/// `HashMap.hash` does.
fn bucket(key: &str, buckets: usize) -> usize {
    let hash = key.encode_utf16().fold(0_u32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(u32::from(unit))
    });
    (hash ^ (hash >> 16)) as usize & (buckets - 1)
}

#[cfg(test)]
mod tests;
