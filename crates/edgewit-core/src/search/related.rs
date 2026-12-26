//! `has_child` and `has_parent` (ADR 0232): the documents whose children, or whose parent, match a query. A parent and its
//! children are on one shard, and have the same id in one hidden field of the `join` field ([`crate::mapping::Join`]). So the
//! ids of the documents that match the inner query are read first, and then the documents of the other side with these ids.
//! <https://docs.opensearch.org/3.10/query-dsl/joining/index/>

use tantivy::{
    DocAddress, DocId, DocSet, Score, TERMINATED, TantivyError,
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
use tally::Tally;

pub mod describe;
pub mod ids;
mod parse;
mod tally;

pub use parse::{has_child, has_parent, parent_id};

/// Up to this many ids are looked up one by one, or one for [`SPARSE`] documents if that is more. Else all documents of the
/// other side are read.
const FEW: u64 = 1024;
const SPARSE: u64 = 128;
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

    /// The inner query for the documents of its relation alone, those that the user's role shows.
    #[must_use]
    pub fn on_own(&self, ctx: &Context<'_>, field: &str, parent: &str) -> Query {
        let relation = match self.side {
            Side::Children { .. } => &*self.relation,
            Side::Parent | Side::ParentOf => parent,
        };
        let own = Query::Term {
            field: field.to_owned(),
            value: relation.into(),
            boost: 1.0,
        };
        Query::Bool(Bool {
            must: vec![(*self.query).clone()],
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

    /// Whether relatives are found of an id that `count` documents with it match. None are of one that none match, even with
    /// `min_children: 0`: the numbers of all ids of the shard include those.
    fn takes(&self, count: u32) -> bool {
        count > 0
            && match self.side {
                Side::Children { least, most } => (least..=most).contains(&count),
                Side::Parent | Side::ParentOf => true,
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
    let inner = query.on_own(ctx, join.field, parent);
    let (ids, tallies) = tallies(ctx, &inner, query.score_mode, &path)?;
    let taken = tallies.iter().map(|tally| {
        query
            .takes(tally.count)
            .then(|| tally.score(query.score_mode) * query.boost)
    });
    let taken: Vec<Option<Score>> = taken.collect();
    let found = query.found(&join, parent);
    let is_taken = |number: usize| taken.get(number).is_some_and(Option::is_some);
    let others = others(ctx, (join.field, &path), &found, &ids, &is_taken);
    let mut documents = Gathering::new(ctx.searcher, name).joined(&path);
    each(ctx, &others, false, &mut |segment, matches| {
        let reader = ctx.searcher.segment_reader(segment);
        let docs = matches.iter().map(|(doc, _)| *doc);
        let numbers = ids.known((segment, reader), &path, docs)?;
        for ((doc, _), number) in matches.iter().zip(numbers) {
            if let Some(score) = number.and_then(|number| *taken.get(number)?) {
                documents.add(DocAddress::new(segment, *doc), score);
            }
        }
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
) -> Result<(Ids, Vec<Tally>), IndexError> {
    let scored = !ctx.nesting.is_unscored() && mode != ScoreMode::None;
    let nesting = Nesting::default();
    let inner = &Context {
        nesting: if scored { nesting } else { nesting.unscored() },
        profile: None,
        ..*ctx
    };
    let compiled = super::clauses::compile(query, inner)?;
    let mut tallies: Vec<Tally> = Vec::new();
    let mut tally = |ids: &mut Ids, segment, matches: &[(DocId, Score)]| {
        let reader = ctx.searcher.segment_reader(segment);
        let docs = matches.iter().map(|(doc, _)| *doc);
        let numbers = ids.numbered((segment, reader), path, docs)?;
        breaker::grew((ids.len() - tallies.len()) * size_of::<Tally>());
        tallies.resize(ids.len(), Tally::default());
        for ((_, score), number) in matches.iter().zip(numbers) {
            if let Some(tally) = number.and_then(|number| tallies.get_mut(number)) {
                tally.add(*score);
            }
        }
        Ok::<_, IndexError>(())
    };
    // The first matches wait until there are enough of them to tell which numbers are worth it.
    let enough = Ids::worth_all(ctx.searcher, path)?;
    let mut waiting: Vec<(u32, Vec<(DocId, Score)>)> = Vec::new();
    let mut count = 0;
    let mut all = None;
    each(inner, &*compiled, scored, &mut |segment, matches| {
        count += matches.len();
        if count < enough {
            breaker::grew(size_of_val(matches));
            waiting.push((segment, matches.to_vec()));
            return Ok(());
        }
        let ids = match &mut all {
            Some(ids) => ids,
            None => all.insert(Ids::of(ctx.searcher, path, count)?),
        };
        for (segment, matches) in waiting.drain(..) {
            tally(ids, segment, &matches)?;
        }
        tally(ids, segment, matches)
    })?;
    let mut ids = all.map_or_else(|| Ids::of(ctx.searcher, path, count), Ok)?;
    for (segment, matches) in waiting {
        tally(&mut ids, segment, &matches)?;
    }
    Ok((ids, tallies))
}

/// The documents of `relation` that may have one of `ids` at `path`, and that the user's role shows.
///
/// # Errors
///
/// Those of the role's filter.
pub fn with_ids(
    ctx: &Context<'_>,
    at: (&str, &str),
    relation: &str,
    ids: &Ids,
) -> Result<BooleanQuery, IndexError> {
    let others = others(ctx, at, &[relation.to_owned()], ids, &|_| true);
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
    is_taken: &dyn Fn(usize) -> bool,
) -> BooleanQuery {
    let set = |path: &str, texts: &mut dyn Iterator<Item = &str>| {
        let terms: Vec<_> = texts.map(|text| keyword_term(ctx, path, text)).collect();
        (Occur::Must, Box::new(TermSetQuery::new(terms)) as Compiled)
    };
    let mut clauses = vec![set(field, &mut found.iter().map(String::as_str))];
    if let Ids::Met(ids) = ids
        && ids.len() as u64 <= FEW.max(ctx.searcher.num_docs() / SPARSE)
    {
        let few = ids.iter().filter(|(_, number)| is_taken(**number));
        clauses.push(set(path, &mut few.map(|(id, _)| &**id)));
    }
    BooleanQuery::new(clauses)
}

/// What [`each`] calls with a segment's number and a block of its matches.
pub type Read<'a> = dyn FnMut(u32, &[(DocId, Score)]) -> Result<(), IndexError> + 'a;

/// Calls `read` with the matches of `query` in each segment, in order and a block at a time.
///
/// # Errors
///
/// Those of `read`, and any tantivy failure.
pub fn each(
    ctx: &Context<'_>,
    query: &dyn TantivyQuery,
    scored: bool,
    read: &mut Read<'_>,
) -> Result<(), IndexError> {
    let io = |err: TantivyError| IndexError::from(std::io::Error::other(err));
    let scoring = if scored {
        EnableScoring::enabled_from_searcher(ctx.searcher)
    } else {
        EnableScoring::disabled_from_searcher(ctx.searcher)
    };
    let mut pace = Pace::default();
    let weight = query.weight(scoring).map_err(io)?;
    for (segment, reader) in (0..).zip(ctx.searcher.segment_readers()) {
        let mut found = weight.scorer(reader, 1.0).map_err(io)?;
        let mut matches = Vec::new();
        let mut doc = found.doc();
        while doc != TERMINATED && !pace.late() {
            if reader
                .alive_bitset()
                .is_none_or(|alive| alive.is_alive(doc))
            {
                matches.push((doc, if scored { found.score() } else { 1.0 }));
            }
            doc = found.advance();
            if matches.len() == BLOCK {
                read(segment, &matches)?;
                matches.clear();
            }
        }
        read(segment, &matches)?;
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
