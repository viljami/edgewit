//! `has_child` and `has_parent` (ADR 0232): the documents whose children, or whose parent, match a query. A parent and its
//! children are on one shard, and have the same id in one hidden field of the `join` field ([`crate::mapping::Join`]). So the
//! ids of the documents that match the inner query are read first, and then the documents of the other side with these ids.
//! <https://docs.opensearch.org/3.10/query-dsl/joining/index/>

use std::ops::RangeInclusive;

use tantivy::{
    COLLECT_BLOCK_BUFFER_LEN, DocId, DocSet, Score, TERMINATED, TantivyError,
    query::{BooleanQuery, EmptyQuery, EnableScoring, Occur, Query as TantivyQuery, TermSetQuery},
};

use super::{
    boolean::rewrite::both,
    compile::{Compiled, Context, compile as compile_one, joined_term, keyword_term, shard_error},
    gathered::Gathering,
    nested::{Nesting, ScoreMode, inner_hits::InnerHits},
    query::{Bool, Query},
};
use crate::{breaker, error::IndexError, mapping::Join, stop::Pace};
use ids::Ids;
use tally::Tallies;

pub mod describe;
pub mod ids;
mod parse;
mod tally;

pub use parse::{has_child, has_parent, parent_id};

/// How many matches are read at a time.
const BLOCK: usize = 1 << 16;

/// A parsed `has_child` or `has_parent`.
#[derive(Debug, Clone, PartialEq)]
pub struct Related {
    pub side: Side,
    /// The relation of the documents that the inner query is about.
    pub relation: String,
    pub query: Box<Query>,
    pub score_mode: ScoreMode,
    pub ignore_unmapped: bool,
    pub inner_hits: Option<Box<InnerHits>>,
    pub boost: f32,
}

/// Whom the inner query is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The children: the least and the most of a parent that may match.
    Children {
        least: u32,
        most: u32,
    },
    Parent,
    /// The parent too, but `relation` is that of its children, the only ones found. No query has it: it is how a
    /// `top_hits` in a `children` finds their documents.
    ParentOf,
}

/// The children of the document `id`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParentId {
    pub relation: Option<String>,
    pub id: String,
    pub ignore_unmapped: bool,
    pub boost: f32,
}

impl Related {
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self.side {
            Side::Children { .. } => "has_child",
            Side::Parent | Side::ParentOf => "has_parent",
        }
    }

    /// The parent of the relation in `join`; `None` when it does not have the relation.
    #[must_use]
    pub fn parent<'a>(&'a self, join: &'a Join<'_>) -> Option<&'a str> {
        match self.side {
            Side::Children { .. } | Side::ParentOf => join.parent_of(&self.relation),
            Side::Parent => join.is_parent(&self.relation).then_some(&*self.relation),
        }
    }

    /// The inner query for the documents of its relation alone, those that the user's role shows. When it `is_unscored`,
    /// nobody reads its scores.
    #[must_use]
    pub fn on_own(
        &self,
        ctx: &Context<'_>,
        (field, parent): (&str, &str),
        is_unscored: bool,
    ) -> Query {
        let relation = match self.side {
            Side::Children { .. } => &*self.relation,
            Side::Parent | Side::ParentOf => parent,
        };
        let own = Query::Term {
            field: field.to_owned(),
            value: relation.into(),
            boost: 1.0,
        };
        // Every document needs no clause of its own where nobody reads its score.
        let is_needed = !is_unscored || !matches!(*self.query, Query::MatchAll { .. });
        Query::Bool(Bool {
            must: is_needed
                .then(|| (*self.query).clone())
                .into_iter()
                .collect(),
            filter: [own].into_iter().chain(ctx.role.cloned()).collect(),
            boost: 1.0,
            ..Bool::default()
        })
    }

    /// The relations of the documents that it finds.
    fn found(&self, join: &Join<'_>, parent: &str) -> Vec<String> {
        match self.side {
            Side::Children { .. } => vec![parent.to_owned()],
            Side::ParentOf => vec![self.relation.clone()],
            Side::Parent => {
                let children = join.relations.get(parent).into_iter().flatten();
                children.map(|child| (*child).to_owned()).collect()
            }
        }
    }

    /// How many documents of an id must match for its relatives to be found: one at least, even with `min_children: 0`,
    /// as an id that none match may have a number too.
    fn counts(&self) -> RangeInclusive<u32> {
        match self.side {
            Side::Children { least, most } => least.max(1)..=most,
            Side::Parent | Side::ParentOf => 1..=u32::MAX,
        }
    }
}

/// The documents of `query` on a shard. No object of a `nested` field has a relation.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a relation that the index does not have, those of the inner query, and the memory
/// limit's.
pub fn compile(ctx: &Context<'_>, query: &Related) -> Result<Compiled, IndexError> {
    let join = ctx.mappings.join();
    let name = query.name();
    let missing = |why: String| {
        if query.ignore_unmapped {
            Ok(Box::new(EmptyQuery) as Compiled)
        } else {
            Err(shard_error(ctx, format!("[{name}] {why}")))
        }
    };
    let Some(join) = join else {
        return missing("no join field has been configured".to_owned());
    };
    if ctx.mappings.hides(join.field) {
        return Ok(Box::new(EmptyQuery));
    }
    let Some(parent) = query.parent(&join) else {
        let role = match query.side {
            Side::Children { .. } | Side::ParentOf => "child",
            Side::Parent => "parent",
        };
        return missing(format!(
            "join field [{}] doesn't hold [{}] as a {role}",
            join.field, query.relation
        ));
    };
    let path = join.ids(parent);
    if ctx.nesting.scope().is_some() || ctx.mappings.hides(&path) {
        return Ok(Box::new(EmptyQuery));
    }
    let is_unscored = ctx.nesting.is_unscored() || query.score_mode == ScoreMode::None;
    let inner = query.on_own(ctx, (join.field, parent), is_unscored);
    let (ids, tallies) = tallies(ctx, &inner, query.score_mode, &path)?;
    let counts = query.counts();
    let score = |number| Some(tallies.score(number, &counts)? * query.boost);
    let found = query.found(&join, parent);
    let others = others(ctx, (join.field, &path), &found, &ids, &|number| {
        score(number).is_some()
    })?;
    let mut documents = Gathering::new(ctx.searcher, name)
        .joined(&path)
        .constant(is_unscored);
    each(ctx, &others, false, &mut |segment, docs, _| {
        let reader = ctx.searcher.segment_reader(segment);
        let numbers = ids.known((segment, reader), &path, docs)?;
        let numbers = docs.iter().zip(numbers);
        let taken = numbers.filter_map(|(doc, number)| Some((*doc, score(number?)?)));
        documents.extend(segment, taken);
        Ok(())
    })?;
    Ok(Box::new(documents.finish()?))
}

/// What the documents that match the inner query make of each id at `path`, by its number.
fn tallies(
    ctx: &Context<'_>,
    query: &Query,
    mode: ScoreMode,
    path: &str,
) -> Result<(Ids, Tallies), IndexError> {
    let scored = !ctx.nesting.is_unscored() && mode != ScoreMode::None;
    let nesting = Nesting::default();
    let inner = &Context {
        nesting: if scored { nesting } else { nesting.unscored() },
        profile: None,
        ..*ctx
    };
    let compiled = super::clauses::compile(query, inner)?;
    let mut tallies = Tallies::new(if scored { mode } else { ScoreMode::None });
    let mut tally = |ids: &mut Ids, segment, docs: &[DocId], scores: &[Score]| {
        let reader = ctx.searcher.segment_reader(segment);
        let numbers = ids.numbered((segment, reader), path, docs)?;
        tallies.grow(ids.len());
        let mut each = scores.iter().copied();
        for number in numbers {
            let score = each.next();
            if let Some(number) = number {
                tallies.add(number, score);
            }
        }
        Ok::<_, IndexError>(())
    };
    // The first matches wait until there are enough of them to tell which numbers are worth it.
    let enough = Ids::worth_all(ctx.searcher, path)?;
    let mut waiting: Vec<(u32, Vec<DocId>, Vec<Score>)> = Vec::new();
    let mut count = 0;
    let mut all = None;
    each(inner, &*compiled, scored, &mut |segment, docs, scores| {
        count += docs.len();
        if count < enough {
            breaker::grew(size_of_val(docs) + size_of_val(scores));
            waiting.push((segment, docs.to_vec(), scores.to_vec()));
            return Ok(());
        }
        let ids = match &mut all {
            Some(ids) => ids,
            None => all.insert(Ids::of(ctx.searcher, path, count)?),
        };
        for (segment, docs, scores) in waiting.drain(..) {
            tally(ids, segment, &docs, &scores)?;
        }
        tally(ids, segment, docs, scores)
    })?;
    let mut ids = all.map_or_else(|| Ids::of(ctx.searcher, path, count), Ok)?;
    for (segment, docs, scores) in waiting {
        tally(&mut ids, segment, &docs, &scores)?;
    }
    Ok((ids, tallies))
}

/// The documents of `relation` whose id at `path` may be one of `ids` that `is_taken`, and that the user's role shows.
///
/// # Errors
///
/// Those of the role's filter.
pub fn with_ids(
    ctx: &Context<'_>,
    at: (&str, &str),
    relation: &str,
    (ids, is_taken): (&Ids, &dyn Fn(u32) -> bool),
) -> Result<BooleanQuery, IndexError> {
    let others = others(ctx, at, &[relation.to_owned()], ids, is_taken)?;
    let mut clauses: Vec<(Occur, Compiled)> = vec![(Occur::Must, Box::new(others))];
    if let Some(role) = ctx.role {
        clauses.push((Occur::Must, compile_one(role, ctx)?));
    }
    Ok(BooleanQuery::new(clauses))
}

/// The documents of the relations `found` that may have one of the `taken` ids.
fn others(
    ctx: &Context<'_>,
    (field, path): (&str, &str),
    found: &[String],
    ids: &Ids,
    is_taken: &dyn Fn(u32) -> bool,
) -> Result<BooleanQuery, IndexError> {
    let set = |path: &str, texts: &[String]| {
        let terms: Vec<_> = texts
            .iter()
            .map(|text| keyword_term(ctx, path, text))
            .collect();
        (Occur::Must, Box::new(TermSetQuery::new(terms)) as Compiled)
    };
    let mut clauses = vec![set(field, found)];
    if let Some(few) = ids.few(ctx.searcher, path, is_taken)? {
        clauses.push(set(path, &few));
    }
    Ok(BooleanQuery::new(clauses))
}

/// What [`each`] calls with a segment's number and a block of its matches: the documents, and their scores if they have any.
pub type Read<'a> = dyn FnMut(u32, &[DocId], &[Score]) -> Result<(), IndexError> + 'a;

/// Calls `read` with the matches of `query` in each segment, in order and a block at a time.
///
/// # Errors
///
/// Those of `read`, and any tantivy failure.
pub fn each(
    ctx: &Context<'_>,
    query: &dyn TantivyQuery,
    with_scores: bool,
    read: &mut Read<'_>,
) -> Result<(), IndexError> {
    let io = |err: TantivyError| IndexError::from(std::io::Error::other(err));
    let scoring = if with_scores {
        EnableScoring::enabled_from_searcher(ctx.searcher)
    } else {
        EnableScoring::disabled_from_searcher(ctx.searcher)
    };
    let mut pace = Pace::default();
    let weight = query.weight(scoring).map_err(io)?;
    for (segment, reader) in (0..).zip(ctx.searcher.segment_readers()) {
        let mut found = weight.scorer(reader, 1.0).map_err(io)?;
        let alive = reader.alive_bitset();
        let is_alive = |doc| alive.is_none_or(|alive| alive.is_alive(doc));
        let mut docs = Vec::new();
        let mut scores = Vec::new();
        let mut some = [0; COLLECT_BLOCK_BUFFER_LEN];
        while found.doc() != TERMINATED && !pace.late() {
            if with_scores {
                let doc = found.doc();
                if is_alive(doc) {
                    docs.push(doc);
                    scores.push(found.score());
                }
                found.advance();
            } else {
                let count = found.fill_buffer(&mut some);
                match alive {
                    None => docs.extend_from_slice(&some[..count]),
                    Some(_) => docs.extend(some[..count].iter().filter(|doc| is_alive(**doc))),
                }
            }
            if docs.len() >= BLOCK {
                read(segment, &docs, &scores)?;
                docs.clear();
                scores.clear();
            }
        }
        read(segment, &docs, &scores)?;
    }
    Ok(())
}

/// The documents of a `parent_id` query, scored by its id.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a relation that the index does not have.
pub fn children_of(ctx: &Context<'_>, query: &ParentId) -> Result<Compiled, IndexError> {
    let missing = |why: String| {
        if query.ignore_unmapped {
            Ok(Box::new(EmptyQuery) as Compiled)
        } else {
            Err(shard_error(ctx, format!("[parent_id] {why}")))
        }
    };
    let Some(join) = ctx.mappings.join() else {
        return missing(format!("no join field found for index [{}]", ctx.index));
    };
    let relation = query.relation.as_deref();
    let Some((parent, relation)) = relation.and_then(|name| Some((join.parent_of(name)?, name)))
    else {
        let relation = relation.unwrap_or("null");
        return missing(format!("no relation found for child [{relation}]"));
    };
    let ids = join.ids(parent);
    if ctx.mappings.hides(join.field) || ctx.mappings.hides(&ids) {
        return Ok(Box::new(EmptyQuery));
    }
    let by_id = joined_term(ctx, &ids, &query.id, query.boost);
    let own = Query::Term {
        field: join.field.to_owned(),
        value: relation.into(),
        boost: 0.0,
    };
    let own = compile_one(&own, &ctx.unscored())?;
    Ok(both(by_id, own))
}
