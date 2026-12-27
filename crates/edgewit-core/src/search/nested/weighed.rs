//! What the text of `nested` objects is scored with: how many objects have a word, or how many documents.

use super::{Nested, aligned::plain::plain, candidates};
use crate::{
    fields,
    mapping::{FieldType, Mappings},
    search::{bm25::object_counts, compile::Context, query::Query},
};

/// The most documents of a shard whose objects are all read for the statistics that score text.
const WEIGHED_DOCS: u64 = 10_000;

/// Whether text scores with the statistics of every object, when there are not too many.
#[must_use]
pub fn counts_all(ctx: &Context<'_>) -> bool {
    let few = ctx.nesting.scope.is_some() || ctx.searcher.num_docs() <= WEIGHED_DOCS;
    few && ctx.peers.searchers.is_empty()
}

/// Whether the scores of `nested` depend on how many objects have its words, and then whether the documents that text is
/// scored with tell how many of their objects have each.
#[must_use]
pub fn words(ctx: &Context<'_>, nested: &Nested) -> (bool, bool) {
    // A text it holds may stand for what scores the same for every object.
    let query = plain(ctx, &nested.query);
    let query = query.as_ref().unwrap_or(&nested.query);
    let is_weighed = candidates::is_weighed(ctx.mappings, query);
    (is_weighed, is_weighed && tell(ctx, query))
}

fn tell(ctx: &Context<'_>, query: &Query) -> bool {
    let documents = match (ctx.nesting.scope, ctx.nesting.counted) {
        (None, _) => ctx.searcher,
        (Some(_), Some(documents)) => documents,
        (Some(_), None) => return false,
    };
    let own = std::slice::from_ref(documents);
    let peers = ctx.peers.searchers;
    let searchers = if peers.is_empty() { own } else { peers };
    let tells = |field: &str| {
        matches!(
            fields::lookup(ctx.mappings, field),
            Some(FieldType::Text(_))
        ) && searchers
            .iter()
            .all(|searcher| object_counts::with_text(searcher, field).is_some())
    };
    counts_words_of(ctx.mappings, query, &tells)
}

/// Whether all that weighs in the scores of `query` are words of fields that `tells` is true of.
fn counts_words_of(mappings: &Mappings, query: &Query, tells: &dyn Fn(&str) -> bool) -> bool {
    let all = |queries: &[Query]| {
        let mut queries = queries.iter();
        queries.all(|query| counts_words_of(mappings, query, tells))
    };
    match query {
        Query::Bool(bool) => all(&bool.must) && all(&bool.should),
        Query::DisMax { queries, .. } => all(queries),
        Query::Boosting(query) => counts_words_of(mappings, &query.positive, tells),
        Query::FunctionScore(query) => counts_words_of(mappings, &query.query, tells),
        Query::Nested(nested) => counts_words_of(mappings, &nested.query, tells),
        _ if !candidates::is_weighed(mappings, query) => true,
        _ => candidates::reads(query).is_some_and(|fields| fields.into_iter().all(tells)),
    }
}
