//! What Lucene's rewrite inlines before it looks at the clauses of a `bool`: a `bool` of one clause, and pure
//! disjunctions.

use super::{
    super::minimum,
    super::{
        compile::{Compiled, Context, compile},
        multi_match::Type,
        query::Query,
    },
};
use crate::error::IndexError;

/// `query`, or the clause it stands for: Lucene replaces a `bool` of one clause by it. A `filter` is only the same
/// where nothing `scores`.
pub(in crate::search) fn lone_clause(query: &Query, scores: bool) -> &Query {
    let Query::Bool(inner) = query else {
        return query;
    };
    let boosted = inner.boost.to_bits() != 1.0_f32.to_bits();
    let minimum = inner.minimum_should_match.as_deref();
    let clause = match (
        inner.must.as_slice(),
        inner.filter.as_slice(),
        inner.should.as_slice(),
    ) {
        ([clause], [], []) if minimum.is_none() => clause,
        ([], [], [clause]) if minimum.is_none_or(|spec| minimum::is_any_enough(spec, 1)) => clause,
        ([], [clause], []) if minimum.is_none() && !scores => clause,
        _ => return query,
    };
    if !inner.must_not.is_empty() || (boosted && scores) {
        return query;
    }
    lone_clause(clause, scores)
}

/// The clauses Lucene's rewrite inlines into a parent's `should` when `query` is a pure disjunction: a `bool` of only
/// `should` clauses with at most one required and no boost, or a `match` that is one on its text field.
pub(super) fn pure_disjunction(
    query: &Query,
    ctx: &Context<'_>,
) -> Result<Option<Vec<Compiled>>, IndexError> {
    match query {
        Query::Bool(inner)
            if inner.must.is_empty()
                && inner.filter.is_empty()
                && inner.must_not.is_empty()
                && !inner.should.is_empty()
                && inner.boost.to_bits() == 1.0_f32.to_bits()
                && inner
                    .minimum_should_match
                    .as_deref()
                    .is_none_or(|spec| minimum::is_any_enough(spec, inner.should.len())) =>
        {
            super::super::limits::check_clauses(ctx, inner.should.len())?;
            let mut parts = Vec::new();
            for clause in &inner.should {
                let clause = lone_clause(clause, true);
                match pure_disjunction(clause, ctx)? {
                    Some(nested) => parts.extend(nested),
                    None => parts.push(compile(clause, ctx)?),
                }
            }
            Ok(Some(parts))
        }
        Query::Match(inner) => match super::super::by_word::by_word(ctx.mappings, inner) {
            Some(words) => pure_disjunction_or_none(&words, ctx, inner.lenient),
            None => super::super::text::disjunction_parts(ctx, inner),
        },
        Query::MatchPhrase(inner) => match super::super::by_word::phrase(ctx.mappings, inner) {
            Some(words) => pure_disjunction_or_none(&words, ctx, inner.lenient),
            None => Ok(None),
        },
        Query::PhrasePrefix(inner) => {
            match super::super::by_word::phrase_prefix(ctx.mappings, inner) {
                Some(words) => pure_disjunction_or_none(&words, ctx, inner.lenient),
                None => Ok(None),
            }
        }
        Query::CombinedFields(inner) => {
            match super::super::combined_fields::rewrite(ctx.mappings, inner) {
                Ok(words) => pure_disjunction(&words, ctx),
                // Refused when it is compiled.
                Err(_) => Ok(None),
            }
        }
        Query::CommonTerms(inner) => {
            pure_disjunction(&super::super::common_terms::rewrite(ctx, inner)?, ctx)
        }
        Query::MoreLikeThis(inner) => {
            pure_disjunction(&super::super::more_like_this::rewrite(ctx, inner)?, ctx)
        }
        Query::MultiMatch(inner) if inner.kind == Type::CrossFields => pure_disjunction(
            &super::super::cross_fields::rewrite(ctx.mappings, inner),
            ctx,
        ),
        Query::MultiMatch(inner) => {
            if let Some(summed) = super::super::multi_match::as_bool(ctx, inner) {
                return pure_disjunction(&Query::Bool(summed), ctx);
            }
            match super::super::multi_match::single_match(ctx, inner) {
                Some(single) => pure_disjunction(&Query::Match(single), ctx),
                None => Ok(None),
            }
        }
        _ => Ok(None),
    }
}

/// As [`pure_disjunction`], with `lenient` none where it fails.
fn pure_disjunction_or_none(
    query: &Query,
    ctx: &Context<'_>,
    lenient: bool,
) -> Result<Option<Vec<Compiled>>, IndexError> {
    match pure_disjunction(query, ctx) {
        Err(_) if lenient => Ok(None),
        parts => parts,
    }
}

#[cfg(test)]
mod tests;
