//! Which fields a query may search (ADR 0112): a field with `index: false` is searched through its doc values, and one
//! without those either, or a `text` field, not at all.

use super::Context;
use crate::{
    error::{ErrorKind, IndexError},
    fields,
    mapping::{FieldType, Mappings, typing::Typed},
    search::uncreated,
};

/// Whether queries can find values of `field`, mapped at `path`.
#[must_use]
pub fn is_searchable(mappings: &Mappings, path: &str, field: &FieldType) -> bool {
    match field {
        // OpenSearch searches geo points whatever their parameters say, and refuses `binary` fields itself.
        FieldType::Object(_)
        | FieldType::GeoPoint
        | FieldType::GeoShape(_)
        | FieldType::XyPoint
        | FieldType::XyShape(_)
        | FieldType::Binary(_)
        | FieldType::Hll(_)
        | FieldType::Knn(_) => true,
        // OpenSearch does not look whether the runs of words are indexed, and finds nothing.
        FieldType::Text(text) if matches!(text.typed, Some(Typed::Runs(_))) => true,
        FieldType::Text(_) | FieldType::Range(_) => mappings.is_indexed(path),
        _ => is_kept(mappings, path),
    }
}

/// Whether the index has the values of the field at `path` in either way.
#[must_use]
pub fn is_kept(mappings: &Mappings, path: &str) -> bool {
    mappings.is_indexed(path) || mappings.has_doc_values(path)
}

/// The mapped field at `path`, for a query that searches its values.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field that cannot be searched.
pub fn searched<'a>(ctx: &Context<'a>, path: &str) -> Result<Option<&'a FieldType>, IndexError> {
    match fields::lookup(ctx.mappings, path) {
        Some(field) if !is_searchable(ctx.mappings, path, field) => {
            if ctx.mappings.is_version(path) {
                let why = format!("Field [{path}] is neither indexed nor has doc_values enabled");
                return Err(uncreated::refused(ctx, why));
            }
            let why = if matches!(field, FieldType::Text(_) | FieldType::Range(_)) {
                "it is not indexed."
            } else {
                "it is both not indexed, and does not have doc_values enabled."
            };
            Err(uncreated::refused(
                ctx,
                format!("Cannot search on field [{path}] since {why}"),
            ))
        }
        field => Ok(field),
    }
}

/// Checks that a `kind` of query, one for the terms of a pattern, can look at those of the field at `path`: the column of
/// a `version` has none.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a `version` field that is not indexed.
pub fn check_words(ctx: &Context<'_>, path: &str, kind: &str) -> Result<(), IndexError> {
    if kind == "term" || !ctx.mappings.is_version(path) || ctx.mappings.is_indexed(path) {
        return searched(ctx, path).map(|_| ());
    }
    let (first, rest) = kind.split_at(1);
    let kind = first.to_uppercase() + rest;
    let why = format!("{kind} queries require the field to be indexed");
    Err(uncreated::refused(ctx, why))
}

/// Checks that the `text` field at `path` can be searched for a phrase of `tokens` tokens.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field that is not indexed, or without the places of its words.
pub fn check_phrase(ctx: &Context<'_>, path: &str, tokens: usize) -> Result<(), IndexError> {
    if tokens > 1 && ctx.mappings.is_starts(path) {
        return Err(no_phrases(ctx, path, "phrase"));
    }
    if tokens > 1 && !(ctx.mappings.is_indexed(path) && ctx.mappings.has_positions(path)) {
        return Err(no_positions(ctx, path));
    }
    searched(ctx, path).map(drop)
}

/// OpenSearch's error for a `kind` of query, a phrase, on the starts below a `search_as_you_type` field.
#[must_use]
pub fn no_phrases(ctx: &Context<'_>, path: &str, kind: &str) -> IndexError {
    let reason = format!(
        "Can only use {kind} queries on text fields - not on [{path}] which is of type [prefix]"
    );
    uncreated::refused(ctx, reason)
}

/// OpenSearch's error for a phrase on a field that has no positions.
#[must_use]
pub fn no_positions(ctx: &Context<'_>, path: &str) -> IndexError {
    let reason =
        format!("field:[{path}] was indexed without position data; cannot run PhraseQuery");
    let cause = IndexError::of(ErrorKind::IllegalStateException, reason.clone());
    uncreated::by(ctx, cause)
}
