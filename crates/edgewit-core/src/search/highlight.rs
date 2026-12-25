//! `highlight` on `_search`: marks the words a query matched in each hit's `_source` values.
//! Edgewit marks whole words of a `text` value, the way the default `unified` highlighter does for the standard
//! analyzer, with fragments cut at word boundaries rather than sentences, and a `keyword` value as a whole.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/highlight/>

use serde_json::Value;

use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    suggest,
};

pub mod length;
mod marker;
mod phrase;
mod spans;
pub(super) mod terms;
mod values;

pub use marker::{Marker, Markers};

/// OpenSearch's names for what reads the whole object, and one entry of `fields`.
const ALL: &str = "highlight";
const ONE: &str = "highlight_field";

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
    /// `max_analyzer_offset`: only the words that start this far into a value or before are marked.
    pub last_start: Option<i32>,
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
        return Err(wrong(field, ALL));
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
        last_start: None,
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
            "require_field_match" => highlight.require_field_match = flag(entry, ALL)?,
            "encoder" => highlight.html = entry.value.to_value() == "html",
            "fields" => fields = field_entries(entry)?,
            "highlight_query" => {}
            _ => {
                if !fragment_option(entry, &mut defaults, ALL)? {
                    return Err(unknown(ALL, entry));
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
            let known = match options_or_tags(entry, &mut options) {
                Ok(false) => Err(unknown(ONE, entry)),
                known => known,
            };
            known.map_err(|err| {
                let at = entry.value.pos;
                let what = format!("failed to parse field [{}]", pattern.name);
                let err = IndexError::x_content(at, "fields", &what, Some(err));
                IndexError::x_content(at, ALL, "failed to parse field [fields]", Some(err))
            })?;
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
        _ => return Err(wrong(entry, ALL)),
    };
    let mut out = Vec::new();
    for object in objects {
        for pattern in object.fields().ok_or_else(|| wrong(entry, ALL))? {
            out.push((
                pattern,
                pattern.value.fields().ok_or_else(|| wrong(pattern, ALL))?,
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
    ) || fragment_option(entry, options, ONE)?)
}

/// Applies a fragment setting; `false` for a key that is not one.
fn fragment_option(
    entry: &Field,
    options: &mut FieldOptions,
    parser: &str,
) -> Result<bool, IndexError> {
    match entry.name.as_str() {
        "fragment_size" => options.fragment_size = count(entry, parser)?,
        "number_of_fragments" => options.number_of_fragments = count(entry, parser)?,
        "offsets" => options.offsets = flag(entry, parser)?,
        "max_analyzer_offset" => options.last_start = Some(length::read(entry, parser)?),
        name => return Ok(ACCEPTED.contains(&name)),
    }
    Ok(true)
}

/// A string or an array of them; numbers and booleans count as their text, as OpenSearch reads them.
fn strings(entry: &Field) -> Result<Vec<String>, IndexError> {
    let text = |value: Value| match value {
        Value::String(text) => Ok(text),
        Value::Number(_) | Value::Bool(_) => Ok(value.to_string()),
        _ => Err(wrong(entry, ALL)),
    };
    match entry.value.to_value() {
        Value::Array(items) => items.into_iter().map(text).collect(),
        value => text(value).map(|one| vec![one]),
    }
}

fn flag(entry: &Field, parser: &str) -> Result<bool, IndexError> {
    match &entry.value.kind {
        Kind::Bool(value) => Ok(*value),
        _ => Err(wrong(entry, parser)),
    }
}

/// A whole number, or a string holding one.
fn count(entry: &Field, parser: &str) -> Result<usize, IndexError> {
    let parsed = match &entry.value.kind {
        Kind::Number(number) => number
            .as_u64()
            .and_then(|number| usize::try_from(number).ok()),
        Kind::String(text) => text.parse().ok(),
        _ => None,
    };
    parsed.ok_or_else(|| wrong(entry, parser))
}

fn unknown(parser: &str, entry: &Field) -> IndexError {
    suggest::unknown_field(parser, entry)
}

fn wrong(entry: &Field, parser: &str) -> IndexError {
    IndexError::x_content(
        entry.value.pos,
        parser,
        &format!("failed to parse field [{}]", entry.name),
        None,
    )
}

#[cfg(test)]
mod tests;
