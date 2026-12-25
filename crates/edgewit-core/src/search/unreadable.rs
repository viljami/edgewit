//! The texts of queries that a filter of their analyzer cannot read, such as a `delimited_payload` that is no number.

use super::{
    compile::{Context, shard_error, text},
    multi_match::Type,
    query::Query,
};
use crate::{
    analysis::Analyzer,
    error::IndexError,
    fields,
    mapping::{FieldType, Seeks},
};

/// Refuses `query` when an analyzer cannot read its text. Its clauses are looked at when they are compiled.
///
/// # Errors
///
/// Those of [`check`].
pub fn query(ctx: &Context<'_>, query: &Query) -> Result<(), IndexError> {
    if !ctx.mappings.analyzers.refuses() {
        return Ok(());
    }
    let (field, named, given, seeks) = match query {
        Query::Match(it) => (&it.field, &it.analyzer, text(&it.query), Seeks::Words),
        Query::MatchPhrase(it) => (&it.field, &it.analyzer, text(&it.query), Seeks::Phrase),
        Query::PhrasePrefix(it) => (&it.field, &it.analyzer, it.query.clone(), Seeks::Phrase),
        Query::MultiMatch(it) if it.kind == Type::CrossFields => {
            let given = text(&it.query);
            let mut fields = it.fields.iter();
            return fields.try_for_each(|(field, _)| {
                of_field(ctx, (field, it.analyzer.as_deref()), &given, Seeks::Words)
            });
        }
        Query::CombinedFields(it) => {
            let mut fields = it.fields.iter();
            return fields
                .try_for_each(|(field, _)| of_field(ctx, (field, None), &it.query, Seeks::Words));
        }
        _ => return Ok(()),
    };
    of_field(ctx, (field, named.as_deref()), &given, seeks)
}

fn of_field(
    ctx: &Context<'_>,
    (field, named): (&str, Option<&str>),
    text: &str,
    seeks: Seeks,
) -> Result<(), IndexError> {
    let analyzer = match fields::lookup(ctx.mappings, field) {
        Some(FieldType::Text(field)) => ctx.mappings.query_analyzer(field, named, seeks),
        Some(FieldType::Completion(field)) if named.is_none() => Some(field.search_analyzer()),
        Some(_) => named.and_then(|name| ctx.mappings.analyzers.analyzer(name)),
        None => None,
    };
    analyzer.map_or(Ok(()), |analyzer| check(ctx, &analyzer, text))
}

/// Refuses `text` when `analyzer` cannot read it.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception`, with the reason as its cause.
pub fn check(ctx: &Context<'_>, analyzer: &Analyzer, text: &str) -> Result<(), IndexError> {
    analyzer.check(text).map_err(|why| {
        let reason = format!("failed to create query: {}", why.reason);
        shard_error(ctx, reason).with_caused_by(why)
    })
}

#[cfg(test)]
mod tests;
