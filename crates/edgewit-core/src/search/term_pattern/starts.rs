//! A `prefix` whose `rewrite` scores its terms, on a `text` field with `index_prefixes`: as in OpenSearch the start is a term
//! of the hidden field with the starts of words, and scores as one.

use tantivy::query::ConstScoreQuery;

use super::{Kind, Matcher, TermPattern, TermScan};
use crate::{
    error::IndexError,
    mapping::words::STARTS,
    search::{
        compile::{Compiled, Context, shard_error},
        dis_max::DisMax,
        rewrite::{self, Method},
    },
};

/// Where the terms of `query` are, if its start is one that the index has, or one letter shorter.
#[must_use]
pub fn path(ctx: &Context<'_>, query: &TermPattern) -> Option<String> {
    let lengths = ctx
        .mappings
        .keeps_starts(&query.field)
        .filter(|_| query.kind == Kind::Prefix)?;
    let length = query.value.encode_utf16().count();
    (length + 1 >= lengths.min && length <= lengths.max).then(|| format!("{}{STARTS}", query.field))
}

/// `query` with `method`, on its hidden field `path`.
///
/// # Errors
///
/// As [`super::compile`].
pub fn compile(
    ctx: &Context<'_>,
    query: &TermPattern,
    (path, method): (&str, Method),
) -> Result<Compiled, IndexError> {
    let lengths = ctx.mappings.keeps_starts(&query.field);
    if lengths.is_some_and(|lengths| query.value.encode_utf16().count() >= lengths.min) {
        return word(ctx, query, path);
    }
    // One letter short: the starts that have one more, and the word itself.
    let matcher = Matcher::one_longer(&query.value);
    let scan = TermScan::new(ctx.schema.text, path, matcher, None);
    let longer = scan.terms(ctx, method)?.into_iter();
    let longer = longer.map(|term| (term, query.boost)).collect();
    Ok(Box::new(DisMax {
        queries: vec![
            rewrite::scored(ctx, (ctx.schema.text, path), longer, method)?,
            word(ctx, query, &query.field)?,
        ],
        tie_breaker: 1.0,
        boost: 1.0,
    }))
}

/// The text of `query` as a term of `path`.
fn word(ctx: &Context<'_>, query: &TermPattern, path: &str) -> Result<Compiled, IndexError> {
    let matcher = Matcher::new(&TermPattern {
        kind: Kind::Term,
        ..query.clone()
    })
    .map_err(|reason| shard_error(ctx, reason))?;
    let scan = TermScan::new(ctx.schema.text, path, matcher, None);
    if query.case_insensitive {
        return Ok(Box::new(ConstScoreQuery::new(Box::new(scan), query.boost)));
    }
    let method = Method::Boolean;
    let terms = scan.terms(ctx, method)?.into_iter();
    let terms = terms.map(|term| (term, query.boost)).collect();
    rewrite::scored(ctx, (ctx.schema.text, path), terms, method)
}
