//! The contexts of the texts in a document (ADR 0166): those that a value names, and those of the fields that the mapping
//! names. Each goes in front of a text's words in its term.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use super::Entry;
use crate::{
    analysis::params,
    error::IndexError,
    fields::{self, Indexed},
    geo::{self, Point, Refusal},
    json_tree,
    mapping::{CompletionField, ContextField, ContextKind, FieldType, Mappings},
};

/// Ends the context of a term, as in Lucene.
pub const END: char = '\u{1d}';
/// [`END`] as text.
pub const ENDS: &str = "\u{1d}";

/// The contexts of a text, each with the place of its [`ContextField`].
pub type Contexts = BTreeSet<(usize, String)>;

/// What a term with the context `value` of the field's context number `of` starts with, without [`END`].
#[must_use]
pub fn start(of: usize, value: &str) -> String {
    format!("{of:02x}{value}")
}

/// The context of a term, and what follows it.
pub(super) fn read(term: &str) -> Option<((usize, &str), &str)> {
    let (context, rest) = term.split_once(END)?;
    let (of, value) = context.split_at_checked(2)?;
    Some(((usize::from_str_radix(of, 16).ok()?, value), rest))
}

/// Reads the `contexts` of a value.
///
/// # Errors
///
/// OpenSearch's errors for a context that the field does not have and for a value of another kind.
pub(super) fn given(fields: &[ContextField], value: &Value) -> Result<Contexts, IndexError> {
    let Value::Object(named) = value else {
        return Err(IndexError::illegal_argument(format!(
            "contexts must be an object or an array , but was [{}]",
            json_tree::token_of(value)
        )));
    };
    let mut found = Contexts::new();
    for (name, value) in named {
        // Of several with a name, the last one counts, and all of them have its values.
        let field = find(fields, name)?;
        let values = match field.kind {
            ContextKind::Category => categories(value)?,
            kind @ ContextKind::Geo(_) => cells(value, kind.length())?,
        };
        for (of, _) in fields
            .iter()
            .enumerate()
            .filter(|(_, field)| field.name == *name)
        {
            found.extend(values.iter().map(|value| (of, value.clone())));
        }
    }
    Ok(found)
}

/// The context called `name`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` naming those that there are.
pub fn find<'a>(fields: &'a [ContextField], name: &str) -> Result<&'a ContextField, IndexError> {
    fields
        .iter()
        .rfind(|field| field.name == name)
        .ok_or_else(|| {
            let names: BTreeSet<&str> = fields.iter().map(|field| field.name.as_str()).collect();
            let names: Vec<&str> = names.into_iter().collect();
            IndexError::illegal_argument(format!(
                "Unknown context name [{name}], must be one of [{}]",
                names.join(", ")
            ))
        })
}

fn categories(value: &Value) -> Result<Vec<String>, IndexError> {
    let is_text = |value: &Value| value.is_string() || value.is_number() || value.is_boolean();
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| {
                if is_text(item) {
                    Ok(params::text(item))
                } else {
                    Err(IndexError::parse(format!(
                        "context array must have string, number or boolean values, but was [{}]",
                        json_tree::token_of(item)
                    )))
                }
            })
            .collect(),
        _ if is_text(value) => Ok(vec![params::text(value)]),
        _ => Err(IndexError::parse(format!(
            "contexts must be a string, number or boolean or a list of string, number or boolean, but was [{}]",
            json_tree::token_of(value)
        ))),
    }
}

fn cells(value: &Value, length: usize) -> Result<Vec<String>, IndexError> {
    let cell = |value: &Value| match geo::parse_any(value) {
        Ok(point) => Ok(geo::hash::of(point, length)),
        Err(Refusal::Malformed(why) | Refusal::OutOfRange(why)) => Err(IndexError::parse(why)),
    };
    match value {
        // A geohash is kept as it is.
        Value::String(text) => Ok(vec![text.chars().take(length).collect()]),
        Value::Array(items) => match items.as_slice() {
            [Value::Number(_), Value::Number(_)] => Ok(vec![cell(value)?]),
            [Value::Number(_), Value::Number(_), ..] => {
                Err(IndexError::parse("only two values [lon, lat] expected"))
            }
            [Value::Number(_), ..] => Err(IndexError::parse("latitude must be a numeric value")),
            items => items.iter().map(cell).collect(),
        },
        _ => Ok(vec![cell(value)?]),
    }
}

/// The contexts that `field` takes from other fields of a document, whose indexed `values` these are.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a category from a field that is neither `keyword` nor `text`.
pub fn of_document<'a>(
    mappings: &Mappings,
    field: &CompletionField,
    values: impl Iterator<Item = &'a (String, Indexed)>,
) -> Result<Contexts, IndexError> {
    let values: Vec<_> = values.collect();
    let mut found = Contexts::new();
    for (of, context) in field.contexts.iter().enumerate() {
        let Some(path) = &context.path else {
            continue;
        };
        let is_text = matches!(
            fields::lookup(mappings, path),
            Some(FieldType::Keyword | FieldType::Text(_))
        );
        for (_, value) in values.iter().filter(|(of, _)| of == path) {
            let value = match (context.kind, value) {
                (ContextKind::Category, Indexed::Keyword(text)) if is_text => mappings
                    .normalizer(path)
                    .map_or_else(|| text.clone(), |by| by.normalize(text)),
                (ContextKind::Category, Indexed::Text(text, _)) => text.clone(),
                (ContextKind::Category, _) => {
                    return Err(IndexError::illegal_argument(format!(
                        "Failed to parse context field [{path}], only keyword and text fields are accepted"
                    )));
                }
                (kind, Indexed::Keyword(point)) => match Point::from_indexed(point) {
                    Some(point) => geo::hash::of(point.stored(), kind.length()),
                    None => continue,
                },
                _ => continue,
            };
            found.insert((of, value));
        }
    }
    Ok(found)
}

/// Checks the `contexts` of `text`, a text of the field at `path`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` when there are none, and for a character that Lucene keeps to itself.
pub(super) fn check(path: &str, text: &str, contexts: &Contexts) -> Result<(), IndexError> {
    if contexts.is_empty() {
        return Err(IndexError::illegal_argument(format!(
            "Contexts are mandatory in context enabled completion field [{path}]"
        )));
    }
    allowed(text)?;
    contexts
        .iter()
        .try_for_each(|(of, value)| allowed(&typed(*of, value)))
}

/// The context `value` as Lucene has it, behind the number of its type.
fn typed(of: usize, value: &str) -> String {
    let of = u8::try_from(of).map_or('\u{ff}', char::from);
    format!("{of}{value}")
}

/// Checks a context that a search looks for, as [`check`] does.
///
/// # Errors
///
/// As [`check`].
pub fn check_wanted(of: usize, value: &str) -> Result<(), IndexError> {
    allowed(&typed(of, value))
}

fn allowed(text: &str) -> Result<(), IndexError> {
    let Some((before, _)) = text.split_once(END) else {
        return Ok(());
    };
    Err(IndexError::illegal_argument(format!(
        "Illegal value [{text}] UTF-16 codepoint [0x1d] at position {} is a reserved character",
        before.encode_utf16().count()
    )))
}

/// The contexts of `entries` by name, as an option of a suggestion shows them.
#[must_use]
pub fn named<'a>(
    fields: &[ContextField],
    entries: impl IntoIterator<Item = &'a Entry<'a>>,
) -> Map<String, Value> {
    let mut sets: Vec<(&str, BTreeSet<&str>)> = Vec::new();
    for (of, value) in entries.into_iter().filter_map(|entry| entry.context) {
        let Some(field) = fields.get(of) else {
            continue;
        };
        match sets.iter_mut().find(|(name, _)| *name == field.name) {
            Some((_, values)) => {
                values.insert(value);
            }
            None => sets.push((&field.name, BTreeSet::from([value]))),
        }
    }
    let shown = sets
        .into_iter()
        .map(|(name, values)| (name.to_owned(), values.into_iter().collect()));
    shown.collect()
}
