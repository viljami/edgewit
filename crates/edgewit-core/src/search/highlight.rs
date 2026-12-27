//! `highlight` on `_search`: marks the words a query matched in each hit's `_source` values, as OpenSearch's `unified`
//! highlighter does (ADR 0294): fragments are sentences, the best ones when there are more than asked for, and a
//! `keyword` value is one as a whole.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/highlight/>

use super::params;
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node, Pos},
    suggest,
};

mod breaks;
mod found;
pub mod length;
mod marker;
mod options;
mod passages;
mod phrase;
mod plain;
mod shown;
mod spans;
pub(super) mod terms;
mod values;

pub use marker::{Marker, Markers};
pub use options::{FieldOptions, Fragmenter, Highlighter, Scanner};

use options::Given;

/// OpenSearch's names for what reads the whole object, and one entry of `fields`.
const ALL: &str = "highlight";
const ONE: &str = "highlight_field";
const FIELDS: &str = "fields";

/// A parsed `highlight` object.
#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    /// Field patterns, each with its own settings.
    pub fields: Vec<FieldOptions>,
    /// `encoder: html`: escape the value before marking it.
    pub html: bool,
}

/// Parses `highlight`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown key or a value of the wrong kind, and
/// `parsing_exception` for `pre_tags` without `post_tags`.
pub fn parse(field: &Field) -> Result<Highlight, IndexError> {
    let Some(entries) = field.value.fields() else {
        let why = format!("Unknown key for a {} in [{ALL}].", field.value.token());
        return Err(IndexError::parsing(why, field.value.pos));
    };
    let mut html = false;
    let mut defaults = Given::default();
    let mut fields = Vec::new();
    for entry in entries {
        match entry.name.as_str() {
            "encoder" => html = params::string(ALL, entry)? == "html",
            "tags_schema" => defaults.schema(entry)?,
            "fields" => {
                fields = field_entries(entry)?;
            }
            _ => {
                if !defaults.read(entry, ALL)? {
                    return Err(suggest::unknown_field(ALL, entry));
                }
            }
        }
    }
    let fields = fields.into_iter();
    let fields = fields
        .map(|(pattern, given)| given.or(&defaults).built(pattern))
        .collect();
    defaults.check_tags(&field.value)?;
    Ok(Highlight { fields, html })
}

/// The settings of the fields that match one pattern.
fn one(pattern: &Field) -> Result<Given, IndexError> {
    let node = &pattern.value;
    let wrong = |at: Pos, why: IndexError| {
        let what = format!("failed to parse field [{}]", pattern.name);
        in_fields(at, IndexError::x_content(at, FIELDS, &what, Some(why)))
    };
    let settings = node.fields().ok_or_else(|| {
        let what = format!("Expected START_OBJECT but was: {}", node.token());
        wrong(node.pos, IndexError::x_content(node.pos, ONE, &what, None))
    })?;
    let mut given = Given::default();
    for entry in settings {
        let is_known = given
            .read(entry, ONE)
            .and_then(|known| Ok(known || given.read_own(entry, ONE)?))
            .map_err(|err| wrong(err.place().unwrap_or(stop(&entry.value)), err))?;
        if !is_known {
            return Err(wrong(
                stop(&entry.value),
                suggest::unknown_field(ONE, entry),
            ));
        }
    }
    let checked = given.check_tags(node);
    checked.map_err(|err| wrong(err.place().unwrap_or(node.pos), err))?;
    Ok(given)
}

/// Where OpenSearch has read to when it refuses `value`: the end of an empty object.
fn stop(value: &Node) -> Pos {
    let is_empty = matches!(value.fields(), Some([]));
    if is_empty { value.end } else { value.pos }
}

/// `fields` as an object of patterns, or an array of one-pattern objects, each with its settings.
fn field_entries(entry: &Field) -> Result<Vec<(&str, Given)>, IndexError> {
    let patterns: Vec<&Field> = match &entry.value.kind {
        Kind::Array(items) => {
            let patterns = items.iter().map(|item| match item.fields() {
                Some([pattern]) => Ok(pattern),
                Some([]) => Err(not_one(item.end)),
                Some([_, next, ..]) => Err(not_one(next.pos)),
                None => Err(not_one(item.pos)),
            });
            patterns.collect::<Result<_, _>>()?
        }
        Kind::Object(patterns) => patterns.iter().collect(),
        _ => return Err(params::refused(ALL, entry)),
    };
    let read = patterns.into_iter();
    let read = read.map(|pattern| Ok((pattern.name.as_str(), one(pattern)?)));
    read.collect()
}

/// The error for an entry of the list `fields` that has none or several.
fn not_one(at: Pos) -> IndexError {
    let what = "can be a single object with any number of fields or an array where each entry is an object with a \
                single field";
    in_fields(at, IndexError::x_content(at, FIELDS, what, None))
}

fn in_fields(at: Pos, why: IndexError) -> IndexError {
    IndexError::x_content(at, ALL, "failed to parse field [fields]", Some(why))
}

#[cfg(test)]
mod tests;
