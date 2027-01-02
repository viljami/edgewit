//! Which documents may match a `nested` query, told from the values its documents have over all their objects.

use tantivy::{
    DocAddress, DocSet, TERMINATED,
    query::{EnableScoring, Query as TantivyQuery},
};

use super::{Nested, Nesting, ScoreMode, levels};
use crate::{
    error::IndexError,
    fields::{self, ID},
    mapping::{FieldType, Mappings},
    search::{
        common_terms,
        compile::{self, Context},
        covering::{Needed, TermsSet},
        more_like_this,
        query::{Bool, Query, Range},
        query_string,
        rewrite::Method,
        script_score::Runs,
        showing::Showing,
        term_pattern::TermPattern,
    },
    stop::Pace,
};

/// `nested` as a query on the documents, when their own values already tell: its query asks for one value of its objects,
/// which some object has when the document has it, and every object scores the same.
#[must_use]
pub fn told(ctx: &Context<'_>, nested: &Nested) -> Option<Query> {
    let query = &*nested.query;
    let (Query::Term { field, .. }
    | Query::Terms { field, .. }
    | Query::Exists { field, .. }
    | Query::Showing(Showing { field, .. })
    | Query::Geo { field, .. }
    | Query::Range(Range { field, .. })
    | Query::TermPattern(TermPattern { field, .. })) = query
    else {
        return None;
    };
    let mapped = fields::lookup(ctx.mappings, field)?;
    let is_own = levels(ctx.mappings, "", field).last() == Some(&&*nested.path);
    if ctx.nesting.scope.is_some()
        || nested.score_mode == ScoreMode::Sum
        || matches!(mapped, FieldType::Object(_))
        || !is_own
        || is_weighed(ctx.mappings, query)
    {
        return None;
    }
    let (scored, unscored) = match nested.score_mode {
        ScoreMode::None => (Vec::new(), vec![query.clone()]),
        _ => (vec![query.clone()], Vec::new()),
    };
    Some(Query::Bool(Bool {
        must: scored,
        filter: unscored,
        boost: nested.boost,
        ..Bool::default()
    }))
}

/// A query that matches every document `query` matches, and more: without what excludes documents, which one object
/// may do and another not, and with the inner query of a `nested` query in its place.
///
/// # Errors
///
/// Those of a malformed `query_string`.
pub fn relaxed(ctx: &Context<'_>, query: &Query) -> Result<Query, IndexError> {
    let all = |queries: &[Query]| {
        let relaxed = queries.iter().map(|query| relaxed(ctx, query));
        relaxed.collect::<Result<Vec<_>, _>>()
    };
    Ok(match query {
        Query::Bool(bool) => Query::Bool(Bool {
            must: all(&bool.must)?,
            filter: all(&bool.filter)?,
            should: all(&bool.should)?,
            must_not: Vec::new(),
            ..bool.clone()
        }),
        Query::DisMax {
            queries,
            tie_breaker,
            boost,
        } => Query::DisMax {
            queries: all(queries)?,
            tie_breaker: *tie_breaker,
            boost: *boost,
        },
        Query::Boosting(query) => relaxed(ctx, &query.positive)?,
        Query::ScriptScore(query) => relaxed(ctx, &query.query)?,
        Query::FunctionScore(query) => relaxed(ctx, &query.query)?,
        Query::ConstantScore { filter, .. } => relaxed(ctx, filter)?,
        // Every document has a score. A script may see something else in one object than in all of them.
        Query::Ltr(_) | Query::Script(_) => Query::MatchAll { boost: 1.0 },
        Query::AllFields(query) => Query::AllFields(Box::new(relaxed(&ctx.all_fields(), query)?)),
        Query::Nested(nested) => relaxed(ctx, &nested.query)?,
        Query::QueryString(query) => relaxed(ctx, &query_string::expand_inside(ctx, query)?)?,
        Query::CommonTerms(query) => common_terms::relaxed(ctx.mappings, query),
        Query::MoreLikeThis(query) => Query::MoreLikeThis(Box::new(more_like_this::relaxed(query))),
        Query::Percolate(query) => Query::Exists {
            field: query.field.clone(),
            boost: query.boost,
        },
        // One object may lie otherwise than all of them do.
        Query::Shape(query) => Query::Exists {
            field: query.field.clone(),
            boost: query.boost,
        },
        // The objects may have more of the terms between them, and other numbers.
        Query::TermsSet(query) => Query::Terms {
            field: query.field.clone(),
            values: query.values.clone(),
            boost: query.boost,
        },
        leaf => leaf.clone(),
    })
}

/// What a document must match to match `bool` and what is around it, for the `nested` queries in it; empty without any.
///
/// # Errors
///
/// Those of [`relaxed`].
pub fn required(ctx: &Context<'_>, bool: &Bool) -> Result<Vec<Query>, IndexError> {
    let clauses = [&bool.must, &bool.filter, &bool.should, &bool.must_not];
    if !clauses.into_iter().flatten().any(has_nested) {
        return Ok(Vec::new());
    }
    let own = bool.must.iter().chain(&bool.filter);
    let own = own.map(|query| relaxed(ctx, query));
    ctx.nesting
        .within
        .iter()
        .cloned()
        .map(Ok)
        .chain(own)
        .collect()
}

/// Whether `query` has a query that is compiled into the documents it finds.
pub(super) fn has_nested(query: &Query) -> bool {
    has(query, &|query| {
        matches!(query, Query::Nested(_) | Query::Percolate(_))
    })
}

/// Whether what `query` finds depends on how many objects have its words.
pub(super) fn counts_words(query: &Query) -> bool {
    has(query, &|query| match query {
        Query::CommonTerms(_) | Query::MoreLikeThis(_) => true,
        Query::Nested(nested) => counts_words(&nested.query),
        _ => false,
    })
}

/// Whether a score of `query` may be a `NaN`, which a script of learning to rank may give.
pub(crate) fn gives_nan(query: &Query) -> bool {
    has(query, &|query| match query {
        Query::Ltr(ltr) => ltr.has_scripts(),
        Query::Nested(nested) => gives_nan(&nested.query),
        _ => false,
    })
}

/// Whether `is_it` is true of `query` or of a query in it on the same objects.
fn has(query: &Query, is_it: &dyn Fn(&Query) -> bool) -> bool {
    let has = |query: &Query| has(query, is_it);
    if is_it(query) {
        return true;
    }
    match query {
        Query::Bool(bool) => [&bool.must, &bool.filter, &bool.should, &bool.must_not]
            .into_iter()
            .flatten()
            .any(has),
        Query::DisMax { queries, .. } => queries.iter().any(has),
        Query::Boosting(query) => has(&query.positive) || has(&query.negative),
        Query::FunctionScore(query) => query.queries().any(has),
        Query::ScriptScore(query) => has(&query.query),
        Query::Ltr(ltr) => ltr.queries().into_iter().any(has),
        Query::ConstantScore { filter, .. } | Query::AllFields(filter) | Query::Outside(filter) => {
            has(filter)
        }
        _ => false,
    }
}

/// Whether the scores of `query` depend on how many objects have its words.
#[must_use]
pub fn is_weighed(mappings: &Mappings, query: &Query) -> bool {
    let any = |queries: &[Query]| queries.iter().any(|query| is_weighed(mappings, query));
    match query {
        Query::MatchAll { .. }
        | Query::Range(_)
        | Query::InBitmap(_)
        | Query::Exists { .. }
        | Query::Showing(_)
        | Query::Ids { .. }
        | Query::Geo { .. }
        | Query::Shape(_)
        | Query::Knn(_)
        | Query::Script(_)
        | Query::ScriptScore(_)
        | Query::DistanceFeature(_)
        | Query::NeuralSparse(_)
        | Query::ConstantScore { .. }
        | Query::AllFields(_)
        | Query::Percolate(_)
        | Query::Refused(_)
        | Query::MatchNone => false,
        Query::Term { field, .. } | Query::TermsSet(TermsSet { field, .. }) => {
            is_weighed_field(mappings, field)
        }
        Query::RankFeature(query) => query.has_mean(),
        Query::TermPattern(query) => query.rewrite.is_some_and(|method| !method.is_constant()),
        Query::Fuzzy(query) => !query.options.rewrite.is_some_and(Method::is_constant),
        // One value of a flag is a `term`.
        Query::Terms { field, .. } => {
            matches!(fields::lookup(mappings, field), Some(FieldType::Boolean))
        }
        Query::Match(query) => query.fuzzy.is_some() || is_weighed_field(mappings, &query.field),
        Query::Bool(bool) => any(&bool.must) || any(&bool.should),
        Query::DisMax { queries, .. } => any(queries),
        Query::Boosting(query) => is_weighed(mappings, &query.positive),
        Query::FunctionScore(query) => is_weighed(mappings, &query.query),
        Query::Nested(nested) => is_weighed(mappings, &nested.query),
        Query::Outside(query) => is_weighed(mappings, query),
        Query::MatchPhrase(_)
        | Query::MultiMatch(_)
        | Query::CombinedFields(_)
        | Query::CommonTerms(_)
        | Query::MoreLikeThis(_)
        | Query::CombinedWord(_)
        | Query::Blended(_)
        | Query::Places(_)
        | Query::Spans(_)
        | Query::Intervals(_)
        | Query::Span(_)
        | Query::QueryString(_)
        | Query::PhrasePrefix(_)
        | Query::Related(_)
        | Query::Ltr(_)
        | Query::ParentId(_) => true,
    }
}

fn is_weighed_field(mappings: &Mappings, field: &str) -> bool {
    matches!(
        fields::lookup(mappings, field),
        Some(FieldType::Text(_) | FieldType::Boolean)
    )
}

/// Whether nobody knows which fields `query` itself reads before it runs.
fn may_read_any(query: &Query) -> bool {
    match query {
        Query::Script(_) => true,
        Query::TermsSet(query) => matches!(query.needed, Needed::Script(_)),
        Query::Exists { field, .. } => field.contains('*'),
        _ => false,
    }
}

/// The fields `query` reads from the objects it runs on, each with those inside it, or `None` when it may read any. A
/// `nested` query in it reads objects of its own.
#[must_use]
pub fn reads(query: &Query) -> Option<Vec<&str>> {
    if may_read_any(query) {
        return None;
    }
    Some(match query {
        // No object has a relation.
        Query::MatchAll { .. }
        | Query::MatchNone
        | Query::Nested(_)
        | Query::Related(_)
        | Query::ParentId(_)
        | Query::Script(_) => Vec::new(),
        Query::Ids { .. } => vec![ID],
        Query::Term { field, .. }
        | Query::Terms { field, .. }
        | Query::Exists { field, .. }
        | Query::Showing(Showing { field, .. })
        | Query::Geo { field, .. } => vec![field],
        Query::TermsSet(query) => query.fields(),
        Query::Range(range) => vec![&range.field],
        Query::InBitmap(query) => vec![&query.field],
        Query::Shape(query) => vec![&query.field],
        Query::Percolate(query) => vec![&query.field],
        Query::RankFeature(query) => vec![&query.field],
        Query::NeuralSparse(query) => vec![&query.field],
        Query::DistanceFeature(query) => vec![&query.field],
        Query::Refused(query) => query.fields(),
        Query::Knn(query) => {
            // Any other filter is for documents.
            let mut fields = match query.filter.as_deref() {
                Some(Query::Nested(nested)) => reads(&nested.query)?,
                _ => Vec::new(),
            };
            fields.push(&query.field);
            fields
        }
        Query::Match(query) => vec![&query.field],
        Query::CommonTerms(query) => vec![&query.field],
        Query::MatchPhrase(query) => vec![&query.field],
        Query::PhrasePrefix(query) => vec![&query.field],
        Query::Places(query) => vec![&query.field],
        Query::Spans(query) => vec![&query.field],
        Query::Intervals(query) => query.fields(),
        Query::Span(query) => query.rule.fields(),
        Query::TermPattern(query) => vec![&query.field],
        Query::ConstantScore { filter, .. } | Query::AllFields(filter) | Query::Outside(filter) => {
            reads(filter)?
        }
        Query::DisMax { queries, .. } => read_by(queries)?,
        Query::Boosting(query) => read_by([&query.positive, &query.negative])?,
        Query::Ltr(ltr) => ltr.reads()?,
        Query::ScriptScore(query) => {
            let mut fields = reads(&query.query)?;
            let Runs::Knn(script) = &query.script else {
                return None;
            };
            fields.extend(script.param("field"));
            fields
        }
        Query::FunctionScore(query) => {
            if query.has_scripts() {
                return None;
            }
            let mut fields = read_by(query.queries())?;
            fields.extend(query.fields());
            fields
        }
        Query::Bool(bool) => {
            let mut fields = read_by(&bool.must)?;
            for clauses in [&bool.filter, &bool.should, &bool.must_not] {
                fields.extend(read_by(clauses)?);
            }
            fields
        }
        Query::Fuzzy(query) => query
            .fields
            .iter()
            .map(|(field, _)| field.as_str())
            .collect(),
        // They name fields by patterns, or none for all of them.
        Query::CombinedWord(query) => query
            .fields
            .iter()
            .map(|(field, _)| field.as_str())
            .collect(),
        Query::Blended(query) => query
            .fields
            .iter()
            .map(|(field, _)| field.as_str())
            .collect(),
        Query::MultiMatch(_)
        | Query::CombinedFields(_)
        | Query::MoreLikeThis(_)
        | Query::QueryString(_) => return None,
    })
}

fn read_by<'a>(queries: impl IntoIterator<Item = &'a Query>) -> Option<Vec<&'a str>> {
    let mut fields = Vec::new();
    for query in queries {
        fields.extend(reads(query)?);
    }
    Some(fields)
}

/// The documents of the shard of `ctx` that match every one of `queries`, in order.
///
/// # Errors
///
/// Those of the queries.
pub fn find(ctx: &Context<'_>, queries: Vec<Query>) -> Result<Vec<DocAddress>, IndexError> {
    let all = Query::Bool(Bool {
        filter: queries,
        boost: 1.0,
        ..Bool::default()
    });
    let ctx = &Context {
        nesting: Nesting {
            candidates: true,
            ..ctx.nesting
        },
        ..*ctx
    };
    matching(ctx, &all)
}

/// The documents that match `query`, in order.
///
/// # Errors
///
/// Those of the query.
pub fn matching(ctx: &Context<'_>, query: &Query) -> Result<Vec<DocAddress>, IndexError> {
    matches_of(ctx, &*compile::compile(query, ctx)?)
}

/// [`matching`] of a query that is compiled.
///
/// # Errors
///
/// Any tantivy failure.
pub fn matches_of(
    ctx: &Context<'_>,
    query: &dyn TantivyQuery,
) -> Result<Vec<DocAddress>, IndexError> {
    let io = |err: tantivy::TantivyError| IndexError::from(std::io::Error::other(err));
    let weight = query
        .weight(EnableScoring::disabled_from_searcher(ctx.searcher))
        .map_err(io)?;
    let mut found = Vec::new();
    let mut pace = Pace::default();
    for (segment, reader) in (0..).zip(ctx.searcher.segment_readers()) {
        let mut scorer = weight.scorer(reader, 1.0).map_err(io)?;
        let mut doc = scorer.doc();
        while doc != TERMINATED && !pace.late() {
            if reader
                .alive_bitset()
                .is_none_or(|alive| alive.is_alive(doc))
            {
                found.push(DocAddress::new(segment, doc));
            }
            doc = scorer.advance();
        }
    }
    Ok(found)
}
