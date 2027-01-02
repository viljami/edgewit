//! `nested` (ADR 0117): documents with an object of a `nested` field that matches the whole inner query by itself.
//!
//! A shard indexes an object's values as its document's. So the inner query without its negations first finds the
//! documents that may match ([`candidates`]); their objects are read from `_source` into an index in memory, one
//! document each ([`objects`]), and the inner query runs there.
//! <https://docs.opensearch.org/3.10/query-dsl/joining/nested/>

use tantivy::{DocAddress, DocId, DocSet, Score, Searcher, TERMINATED, query::EnableScoring};

use super::{
    boolean::scores,
    compile::{Compiled, Context},
    full_text::{flag, text},
    knn::Near,
    limits, named,
    query::{self, Query, boost, unsupported},
    uncreated,
};
use crate::{
    error::IndexError,
    fields,
    json_tree::{Kind, Node},
    mapping::{FieldType, Mappings},
};
use inner_hits::InnerHits;
use joined::Joined;
use objects::Objects;

pub mod aligned;
pub mod candidates;
mod explained;
pub mod inner_hits;
mod joined;
pub mod objects;
mod weighed;

/// The most objects of a document that columns tell apart: a query keeps a bit for each.
pub const MOST_OBJECTS: usize = 64;

/// A parsed `nested` query.
#[derive(Debug, Clone, PartialEq)]
pub struct Nested {
    pub path: String,
    pub query: Box<Query>,
    pub score_mode: ScoreMode,
    pub ignore_unmapped: bool,
    pub inner_hits: Option<Box<InnerHits>>,
    pub boost: f32,
}

/// How the scores of a document's objects make its score.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoreMode {
    Avg,
    Sum,
    Min,
    Max,
    None,
}

/// What a query inside or beside a `nested` query runs on.
#[derive(Clone, Copy, Default)]
pub struct Nesting<'a> {
    /// The objects it runs on; `None` for the documents of a shard.
    scope: Option<&'a Objects>,
    /// Queries that every document the search takes matches, so that objects of others need not be read.
    within: &'a [Query],
    /// Whether nobody reads its scores.
    unscored: bool,
    /// The nearest documents of the `knn` queries in it.
    near: Option<&'a Near<'a>>,
    /// Documents to count words in, when the objects at hand are only some.
    counted: Option<&'a Searcher>,
    /// Whether it looks for the documents whose objects may match, not for matches.
    candidates: bool,
    /// Whether words are counted by object, where the documents tell them apart, and not by document.
    counts_objects: bool,
    /// How many `nested` parts of the request it is in, below which its queries are checked.
    depth: usize,
}

impl<'a> Nesting<'a> {
    /// For queries on `objects`, whose documents `near` finds, in `depth` aggregations.
    #[must_use]
    pub fn on(objects: &'a Objects, near: &'a Near<'a>, depth: usize) -> Self {
        Self {
            scope: Some(objects),
            near: Some(near),
            depth,
            ..Self::default()
        }
    }

    /// The objects that its queries run on, when they do not run on documents.
    #[must_use]
    pub fn scope(&self) -> Option<&'a Objects> {
        self.scope
    }

    /// For queries on `objects`, which are inside those that its own run on.
    #[must_use]
    pub fn inside(self, objects: &'a Objects) -> Self {
        Self {
            scope: Some(objects),
            within: &[],
            candidates: false,
            depth: self.depth + 1,
            ..self
        }
    }

    /// The documents to count words in, when the objects at hand are only some.
    #[must_use]
    pub fn counted(&self) -> Option<&'a Searcher> {
        self.counted
    }

    #[must_use]
    pub fn near(&self) -> Option<&'a Near<'a>> {
        self.near
    }

    /// Whether its queries run on documents, and not for what their objects may match.
    #[must_use]
    pub fn is_on_documents(&self) -> bool {
        self.scope.is_none() && !self.candidates
    }

    /// Whether a word counts once for each object that has it.
    #[must_use]
    pub fn counts_objects(&self) -> bool {
        self.counts_objects
    }

    /// Whether its queries look for the documents whose objects may match.
    #[must_use]
    pub fn finds_candidates(&self) -> bool {
        self.candidates
    }

    /// For queries whose documents all match `within`.
    #[must_use]
    pub fn within(self, within: &'a [Query]) -> Self {
        Self { within, ..self }
    }

    /// The queries that every document the search takes matches.
    #[must_use]
    pub fn all_match(self) -> &'a [Query] {
        self.within
    }

    /// For queries whose scores decide what matches.
    #[must_use]
    pub fn scored(self) -> Self {
        Self {
            unscored: false,
            ..self
        }
    }

    #[must_use]
    pub fn is_unscored(self) -> bool {
        self.unscored
    }

    /// For queries nobody reads the scores of.
    #[must_use]
    pub fn unscored(self) -> Self {
        Self {
            unscored: true,
            ..self
        }
    }
}

/// Parses `{"nested": {"path": "p", "query": {…}}}` with `score_mode`, `ignore_unmapped`, `inner_hits` and `boost`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter, `illegal_argument_exception` for a missing `path` or
/// `query` or an unknown `score_mode`, and those of the inner query and of `inner_hits`.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let Some(params) = body.fields() else {
        return Err(IndexError::parsing(
            "[nested] query malformed, no start_object after query name",
            body.pos,
        ));
    };
    let (mut path, mut inner, mut inner_hits) = (None, None, None);
    let mut named = Vec::new();
    let (mut weight, mut score_mode, mut ignore_unmapped) = (1.0, ScoreMode::Avg, false);
    for param in params {
        match param.name.as_str() {
            "path" => path = Some(text(&param.value)),
            "query" if query::is_nothing(&param.value) => {}
            "query" => {
                if let Kind::Array(_) = param.value.kind {
                    let pos = query::one_further(&param.value);
                    return Err(query::unsupported_at("nested", param, pos));
                }
                let (query, found) = named::collecting(|| query::inner("nested", param));
                inner = Some(query?);
                named = found;
            }
            "boost" => weight = boost("nested", &param.value)?,
            "score_mode" => {
                score_mode = ScoreMode::parse(&text(&param.value))
                    .map_err(|error| error.read_at(param.value.pos))?;
            }
            "ignore_unmapped" => ignore_unmapped = flag(&param.value)?,
            "inner_hits" => inner_hits = Some(Box::new(inner_hits::parse(&param.value)?)),
            "_name" => {}
            _ => return Err(unsupported("nested", param)),
        }
    }
    if let Some(inner_hits) = &mut inner_hits {
        inner_hits.name_queries(named);
    }
    let missing = |what| IndexError::illegal_argument(format!("[nested] requires '{what}' field"));
    Ok(Query::Nested(Nested {
        path: path.ok_or_else(|| missing("path"))?,
        query: Box::new(inner.ok_or_else(|| missing("query"))?),
        score_mode,
        ignore_unmapped,
        inner_hits,
        boost: weight,
    }))
}

impl ScoreMode {
    /// The mode of this `name`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for another name.
    pub(in crate::search) fn parse(name: &str) -> Result<Self, IndexError> {
        Ok(match name {
            "avg" => Self::Avg,
            "sum" => Self::Sum,
            "min" => Self::Min,
            "max" => Self::Max,
            "none" => Self::None,
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "No score mode for child query [{name}] found"
                )));
            }
        })
    }
}

/// The documents of `query` on a shard, or its objects inside another `nested` query's.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a path that is no `nested` field, those of the inner query, and the
/// memory limit's.
pub fn compile(ctx: &Context<'_>, query: &Nested) -> Result<Compiled, IndexError> {
    limits::check_depth(ctx, ctx.nesting.depth, query)?;
    let mut joined = Joined::new(ctx.searcher, query.score_mode, query.boost);
    if is_mapped(ctx, query)? {
        if let Some(address) = ctx.explained {
            return explained::compile(ctx, query, joined, address);
        }
        if let Some(told) = candidates::told(ctx, query) {
            return super::compile::compile(&told, ctx);
        }
        let scored = !ctx.nesting.unscored && query.score_mode != ScoreMode::None;
        let read = objects::Reading {
            query,
            scored,
            scripted: false,
            shown: None,
        };
        let mut unread = None;
        if let Some(plan) = aligned::plan(ctx, query, scored) {
            let parents = objects::parents(ctx, query)?;
            let told = plan.answer(ctx, query, &parents)?;
            for (parent, score) in told.matches {
                joined.push(parent, score);
            }
            unread = Some(told.unread);
        }
        // Without documents, for the errors of the inner query.
        objects::each(ctx, &read, unread.as_deref(), &mut |ctx, objects| {
            joined.add(objects, &matches(ctx, &query.query)?);
            Ok(())
        })?;
        joined.documents.sort();
    }
    Ok(Box::new(joined.documents.finish()?))
}

/// Whether the index has the `nested` field of `query`; not having it is an error unless it is `ignore_unmapped`.
pub(super) fn is_mapped(ctx: &Context<'_>, query: &Nested) -> Result<bool, IndexError> {
    let path = &query.path;
    let refused = |why: String| uncreated::state(ctx, format!("[nested] {why}"));
    match fields::lookup(ctx.mappings, path) {
        Some(FieldType::Object(_)) if ctx.mappings.is_nested(path) => {}
        Some(FieldType::Object(_)) => {
            return Err(refused(format!(
                "nested object under path [{path}] is not of nested type"
            )));
        }
        _ if query.ignore_unmapped => return Ok(false),
        _ => {
            return Err(refused(format!(
                "failed to find nested object under path [{path}]"
            )));
        }
    }
    match ctx.nesting.scope {
        Some(outer) if !is_under(path, outer.path()) => Err(refused(format!(
            "path [{path}] is not inside [{}], whose objects the query runs on",
            outer.path()
        ))),
        _ => Ok(true),
    }
}

/// Whether the field at `path` is inside the object at `outer`; the root holds every field.
#[must_use]
pub fn is_under(path: &str, outer: &str) -> bool {
    outer.is_empty()
        || path
            .strip_prefix(outer)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// The `nested` fields from `outer`, which is not one of them, down to `path`.
#[must_use]
pub fn levels<'a>(mappings: &Mappings, outer: &str, path: &'a str) -> Vec<&'a str> {
    let ends = path.match_indices('.').map(|(dot, _)| dot);
    ends.chain([path.len()])
        .map(|end| &path[..end])
        .filter(|at| is_under(at, outer) && mappings.is_nested(at))
        .collect()
}

/// The objects of `ctx` that `query` matches, with their scores, or 0 where scores do not count: a query that cannot score
/// an object fails only when it is asked to.
///
/// # Errors
///
/// Those of the query.
pub(super) fn matches(ctx: &Context<'_>, query: &Query) -> Result<Vec<(DocId, Score)>, IndexError> {
    let io = |err: tantivy::TantivyError| IndexError::from(std::io::Error::other(err));
    let weight = super::compile::compile(query, ctx)?
        .weight(EnableScoring::enabled_from_searcher(ctx.searcher))
        .map_err(io)?;
    // The objects are one segment, or none.
    let [segment, ..] = ctx.searcher.segment_readers() else {
        return Ok(Vec::new());
    };
    if !ctx.nesting.unscored {
        return scores(weight.as_ref(), segment, 1.0).map_err(io);
    }
    let mut scorer = weight.scorer(segment, 1.0).map_err(io)?;
    let mut found = Vec::new();
    while scorer.doc() != TERMINATED {
        found.push((scorer.doc(), 0.0));
        scorer.advance();
    }
    Ok(found)
}

/// The place of an object among those of its scope.
fn address(object: DocId) -> DocAddress {
    DocAddress::new(0, object)
}

#[cfg(test)]
mod tests;
