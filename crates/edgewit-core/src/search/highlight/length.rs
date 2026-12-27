//! How long a value may be to be marked, and how far into it words are: `max_analyzer_offset` and the setting
//! `index.highlight.max_analyzed_offset` (ADR 0237). Both count as Java does, in UTF-16 units.

use std::borrow::Cow;

use num_traits::AsPrimitive;
use tantivy::DocId;

use super::{FieldOptions, Highlight, marker::Token, params};
use crate::{
    error::IndexError,
    java_number,
    json_tree::{Field, Kind},
};

const PARAM: &str = "max_analyzer_offset";
const SETTING: &str = "[index.highlight.max_analyzed_offset]";

/// The field of a hit that is split into words again.
pub struct Read<'a> {
    pub name: &'a str,
    pub values: &'a [Cow<'a, str>],
    pub doc: DocId,
}

/// Reads a whole number, its fraction cut.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for anything else.
pub fn read(entry: &Field, parser: &str) -> Result<i32, IndexError> {
    match entry.value.kind {
        Kind::Number(_) | Kind::String(_) => {
            let text = entry.value.as_text();
            let number = java_number::parse_double(&text);
            let number = number
                .ok_or_else(|| params::failed(parser, entry, IndexError::number_format(&text)))?;
            Ok(number.as_())
        }
        _ => Err(params::refused(parser, entry)),
    }
}

/// Refuses a limit below one, whether there are hits or not.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn positive(highlight: &Highlight) -> Result<(), IndexError> {
    let limits = highlight.fields.iter().filter_map(|field| field.last_start);
    match limits.into_iter().find(|limit| *limit <= 0) {
        Some(limit) => Err(IndexError::illegal_argument(format!(
            "the value [{limit}] of {PARAM} is invalid"
        ))),
        None => Ok(()),
    }
}

/// Refuses to go further into a value than `longest`, the limit of an index with its name: by the `options` of a field,
/// or without any by its length, if it is `read` at all.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check(
    longest: Option<(usize, &str)>,
    options: &FieldOptions,
    read: Option<&Read<'_>>,
) -> Result<(), IndexError> {
    let Some((longest, index)) = longest else {
        return Ok(());
    };
    let what = match (options.last_start, read) {
        (Some(last), _) if usize::try_from(last).is_ok_and(|last| last > longest) => {
            format!("{PARAM} has exceeded")
        }
        (None, Some(Read { name, values, doc })) if units(values) > longest => {
            format!("The length of [{name}] field of [{doc}] doc of [{index}] index has exceeded")
        }
        _ => return Ok(()),
    };
    Err(IndexError::illegal_argument(format!(
        "{what} [{longest}] - maximum allowed to be analyzed for highlighting. This maximum can be set by changing the \
         {SETTING} index level setting. For large texts, indexing with offsets or term vectors is recommended!"
    )))
}

/// Refuses each of `values` of the field `name` of the document `id` that is longer than `longest`, unless the `options`
/// cut it: those of [`super::plain`].
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check_each(
    longest: Option<(usize, &str)>,
    options: &FieldOptions,
    (name, id): (&str, &str),
    values: &[Cow<'_, str>],
) -> Result<(), IndexError> {
    let Some((longest, index)) = longest.filter(|_| options.last_start.is_none()) else {
        return Ok(());
    };
    if values
        .iter()
        .all(|value| value.encode_utf16().count() <= longest)
    {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "The length of [{name}] field of [{id}] doc of [{index}] index has exceeded [{longest}] - maximum allowed to \
         be analyzed for highlighting. This maximum can be set by changing the {SETTING} index level setting. For \
         large texts, indexing with offsets or term vectors, and highlighting with unified or fvh highlighter is \
         recommended!"
    )))
}

/// The first `last` UTF-16 units of `text`.
#[must_use]
pub fn cut(text: &str, last: Option<i32>) -> &str {
    let Some(last) = last.and_then(|last| usize::try_from(last).ok()) else {
        return text;
    };
    let mut units = 0;
    let end = text.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > last
    });
    end.map_or(text, |(end, _)| &text[..end])
}

/// The length of `values`, with one between two.
fn units(values: &[Cow<'_, str>]) -> usize {
    let lengths = values.iter().map(|value| value.encode_utf16().count() + 1);
    lengths.sum::<usize>().saturating_sub(1)
}

/// Whether `token` starts at `last` in its value or before.
#[must_use]
pub fn is_within(token: &Token<'_>, values: &[Cow<'_, str>], last: i32) -> bool {
    let before = &values[token.value][..token.start];
    let last = usize::try_from(last).unwrap_or(0);
    before.len() <= last || before.encode_utf16().take(last + 1).count() <= last
}

#[cfg(test)]
mod tests;
