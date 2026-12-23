//! `highlight` on `_search`: marks the words a query matched in each hit's `_source` values.
//! Edgewit marks whole words of a `text` value, the way the default `unified` highlighter does for the standard
//! analyzer, with fragments cut at word boundaries rather than sentences, and a `keyword` value as a whole.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/highlight/>

use serde_json::Value;

use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
};

mod marker;
mod phrase;
mod terms;
mod values;

pub use marker::{Marker, Markers};

const DEFAULT_FRAGMENT_SIZE: usize = 100;
const DEFAULT_FRAGMENTS: usize = 5;

/// A parsed `highlight` object.
#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    pub pre_tags: Vec<String>,
    pub post_tags: Vec<String>,
    /// Field patterns, each with its own fragment settings.
    pub fields: Vec<FieldOptions>,
    /// `require_field_match` (default `true`): only fields a query clause names are marked.
    pub require_field_match: bool,
    /// `encoder: html`: escape the value before marking it.
    pub html: bool,
}

/// One entry of `fields`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldOptions {
    pub pattern: String,
    pub fragment_size: usize,
    /// `0`: the whole value as one fragment.
    pub number_of_fragments: usize,
    /// `offsets`, which OpenSearch does not have: show where the marked words stand in the values too.
    pub offsets: bool,
}

/// The settings a `highlight` object and each of its fields may carry and Edgewit applies or accepts.
const ACCEPTED: &[&str] = &[
    "type",
    "boundary_scanner",
    "boundary_chars",
    "boundary_max_scan",
    "fragmenter",
    "order",
    "tags_schema",
    "no_match_size",
    "phrase_limit",
    "max_analyzed_offset",
    "force_source",
    "fragment_offset",
];

/// Parses `highlight`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown key or a value of the wrong kind, and
/// `parsing_exception` for `pre_tags` without `post_tags`.
pub fn parse(field: &Field) -> Result<Highlight, IndexError> {
    let Some(entries) = field.value.fields() else {
        return Err(wrong(field));
    };
    let mut highlight = Highlight {
        pre_tags: vec!["<em>".into()],
        post_tags: vec!["</em>".into()],
        fields: Vec::new(),
        require_field_match: true,
        html: false,
    };
    let mut defaults = FieldOptions {
        pattern: String::new(),
        fragment_size: DEFAULT_FRAGMENT_SIZE,
        number_of_fragments: DEFAULT_FRAGMENTS,
        offsets: false,
    };
    let mut fields = Vec::new();
    let (mut pre, mut post) = (false, false);
    for entry in entries {
        match entry.name.as_str() {
            "pre_tags" => {
                highlight.pre_tags = strings(entry)?;
                pre = true;
            }
            "post_tags" => {
                highlight.post_tags = strings(entry)?;
                post = true;
            }
            "require_field_match" => highlight.require_field_match = flag(entry)?,
            "encoder" => highlight.html = entry.value.to_value() == "html",
            "fields" => fields = field_entries(entry)?,
            "highlight_query" => {}
            _ => {
                if !fragment_option(entry, &mut defaults)? {
                    return Err(unknown("highlight", entry));
                }
            }
        }
    }
    for (pattern, settings) in fields {
        let mut options = FieldOptions {
            pattern: pattern.name.clone(),
            ..defaults.clone()
        };
        for entry in settings {
            if !options_or_tags(entry, &mut options)? {
                return Err(IndexError::x_content(
                    entry.value.pos,
                    "highlight",
                    "failed to parse field [fields]",
                    Some(unknown("highlight_field", entry)),
                ));
            }
        }
        highlight.fields.push(options);
    }
    if pre && !post {
        return Err(IndexError::parsing(
            "pre_tags are set but post_tags are not set",
            field.value.end,
        ));
    }
    Ok(highlight)
}

/// `fields` as an object of patterns, or an array of one-pattern objects.
fn field_entries(entry: &Field) -> Result<Vec<(&Field, &[Field])>, IndexError> {
    let objects: Vec<&Node> = match &entry.value.kind {
        Kind::Array(items) => items.iter().collect(),
        Kind::Object(_) => vec![&entry.value],
        _ => return Err(wrong(entry)),
    };
    let mut out = Vec::new();
    for object in objects {
        for pattern in object.fields().ok_or_else(|| wrong(entry))? {
            out.push((
                pattern,
                pattern.value.fields().ok_or_else(|| wrong(pattern))?,
            ));
        }
    }
    Ok(out)
}

/// A per-field setting; the tags and the field match apply to the whole request in Edgewit.
fn options_or_tags(entry: &Field, options: &mut FieldOptions) -> Result<bool, IndexError> {
    Ok(matches!(
        entry.name.as_str(),
        "pre_tags"
            | "post_tags"
            | "require_field_match"
            | "encoder"
            | "highlight_query"
            | "matched_fields"
    ) || fragment_option(entry, options)?)
}

/// Applies a fragment setting; `false` for a key that is not one.
fn fragment_option(entry: &Field, options: &mut FieldOptions) -> Result<bool, IndexError> {
    match entry.name.as_str() {
        "fragment_size" => options.fragment_size = count(entry)?,
        "number_of_fragments" => options.number_of_fragments = count(entry)?,
        "offsets" => options.offsets = flag(entry)?,
        name => return Ok(ACCEPTED.contains(&name)),
    }
    Ok(true)
}

/// A string or an array of them; numbers and booleans count as their text, as OpenSearch reads them.
fn strings(entry: &Field) -> Result<Vec<String>, IndexError> {
    let text = |value: Value| match value {
        Value::String(text) => Ok(text),
        Value::Number(_) | Value::Bool(_) => Ok(value.to_string()),
        _ => Err(wrong(entry)),
    };
    match entry.value.to_value() {
        Value::Array(items) => items.into_iter().map(text).collect(),
        value => text(value).map(|one| vec![one]),
    }
}

fn flag(entry: &Field) -> Result<bool, IndexError> {
    match &entry.value.kind {
        Kind::Bool(value) => Ok(*value),
        _ => Err(wrong(entry)),
    }
}

/// A whole number, or a string holding one.
fn count(entry: &Field) -> Result<usize, IndexError> {
    let parsed = match &entry.value.kind {
        Kind::Number(number) => number
            .as_u64()
            .and_then(|number| usize::try_from(number).ok()),
        Kind::String(text) => text.parse().ok(),
        _ => None,
    };
    parsed.ok_or_else(|| wrong(entry))
}

fn unknown(parser: &str, entry: &Field) -> IndexError {
    IndexError::x_content(
        entry.pos,
        parser,
        &format!("unknown field [{}]", entry.name),
        None,
    )
}

fn wrong(entry: &Field) -> IndexError {
    IndexError::x_content(
        entry.value.pos,
        "highlight",
        &format!("failed to parse field [{}]", entry.name),
        None,
    )
}

#[cfg(test)]
mod tests;
