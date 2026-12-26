//! `children` and `parent` (ADR 0232): from the documents of the bucket above to their children of one relation, or from
//! children to their parents. A parent's children may be in any segment of the shard. So while the search runs, a shard
//! only keeps which documents of the bucket have the relation ([`collect`]). Once it has run, one pass over the documents
//! of the other side gives each to the buckets that hold its parent or child ([`settle`]).
//! <https://docs.opensearch.org/3.10/aggregations/bucket/children/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/parent/>

use tantivy::{DocId, SegmentOrdinal, SegmentReader};

use super::{
    Agg, Aggregating,
    finish::{Shard, finish},
    leaves, nested,
    plan::Plan,
    reader::Reader,
    request::AggKind,
    state::{Bucket, State},
};
use crate::{
    breaker,
    error::IndexError,
    json_tree::Node,
    mapping::Mappings,
    search::{
        column::{Columns, Keywords},
        nested::ScoreMode,
        query::Query,
        related::{self, Related, Side, ids::Ids},
    },
    stop,
};

use grouped::Grouped;

mod grouped;

pub(super) const CHILDREN: &str = "children";
pub(super) const PARENT: &str = "parent";

/// Which documents the aggregation leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Joined {
    /// The relation of the children, for either aggregation.
    pub children: String,
    /// Whether it leads to them, not to their parents.
    pub is_down: bool,
}

impl Joined {
    #[must_use]
    pub fn name(&self) -> &'static str {
        if self.is_down { CHILDREN } else { PARENT }
    }

    /// The documents that it leads to from those that `query` finds, all with the score 1.
    #[must_use]
    pub fn query(&self, query: Query) -> Query {
        let side = if self.is_down {
            Side::ParentOf
        } else {
            Side::Children {
                least: 1,
                most: u32::MAX,
            }
        };
        Query::Related(Related {
            side,
            relation: self.children.clone(),
            query: Box::new(query),
            score_mode: ScoreMode::None,
            ignore_unmapped: true,
            inner_hits: None,
            boost: 1.0,
        })
    }

    /// The way it takes in an index with `mappings`; `None` when no children there have the relation.
    #[must_use]
    pub fn way(&self, mappings: &Mappings) -> Option<Way> {
        let join = mappings.join()?;
        let parent = join.parent_of(&self.children)?;
        let ids = join.ids(parent);
        if mappings.hides(join.field) || mappings.hides(&ids) {
            return None;
        }
        let (from, to) = if self.is_down {
            (parent, &*self.children)
        } else {
            (&*self.children, parent)
        };
        Some(Way {
            field: join.field.to_owned(),
            ids,
            from: from.to_owned(),
            to: to.to_owned(),
        })
    }
}

/// From the documents of one relation to those of another that have the same id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Way {
    /// The `join` field.
    field: String,
    /// The hidden field of the ids.
    ids: String,
    from: String,
    to: String,
}

/// The aggregation of type `kind` called `name` with the body `node`, or `None` when it is neither of the two.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter or a missing `type`.
pub fn parse(kind: &str, name: &str, node: &Node) -> Result<Option<AggKind>, IndexError> {
    if !matches!(kind, CHILDREN | PARENT) {
        return Ok(None);
    }
    let children = nested::only_text(kind, name, node, "type")?.ok_or_else(|| {
        IndexError::parsing(
            format!("Missing [child_type] field for {kind} aggregation [{name}]"),
            node.end,
        )
    })?;
    let is_down = kind == CHILDREN;
    Ok(Some(AggKind::Joined(Joined { children, is_down })))
}

/// The relations of a segment's documents.
#[derive(Debug)]
pub struct Relations {
    column: Keywords,
    /// The number of the relation that the aggregation starts from.
    from: u64,
}

impl Relations {
    /// `None` when no document of the segment has the relation.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn open(segment: &SegmentReader, way: &Way) -> tantivy::Result<Option<Self>> {
        let columns = Columns::open(segment, &way.field)?;
        let Some(column) = columns.only_text() else {
            return Ok(None);
        };
        let from = column.dictionary().term_ord(&way.from)?;
        Ok(from.map(|from| Self {
            column: column.clone(),
            from,
        }))
    }
}

/// The documents of a bucket that have the relation the aggregation starts from.
#[derive(Debug, Clone, Default)]
pub struct Found(Vec<(SegmentOrdinal, DocId)>);

impl Found {
    /// Adds what was found for another bucket that is now one with this.
    pub(super) fn merge(&mut self, other: Self) {
        self.extend(other.0.into_iter());
    }

    fn extend(&mut self, more: impl Iterator<Item = (SegmentOrdinal, DocId)>) {
        let held = self.0.capacity();
        self.0.extend(more);
        breaker::grew((self.0.capacity() - held) * size_of::<(SegmentOrdinal, DocId)>());
    }
}

/// Adds those of `docs` that have the relation to `found`.
pub(super) fn collect(reader: &Reader, found: &mut Found, docs: &[DocId]) {
    if let Some(relations) = &reader.relations {
        let column = relations.column.ords();
        let related = docs
            .iter()
            .filter(|doc| column.first(**doc) == Some(relations.from));
        found.extend(related.map(|doc| (reader.segment, *doc)));
    }
}

/// Whether one of `aggs`, at any depth, is a `children` or `parent`.
#[must_use]
pub fn is_in(aggs: &[Agg]) -> bool {
    aggs.iter()
        .any(|agg| matches!(agg.kind, AggKind::Joined(_)) || is_in(&agg.subs))
}

/// Gives the aggregations inside the `children` and `parent` of `aggs` their documents. `states` holds the states of
/// `aggs` in each of the buckets above.
///
/// # Errors
///
/// Those of the aggregations inside, and the memory limit's.
pub fn settle(
    aggs: &[Agg],
    plans: &[Plan],
    states: Vec<&mut [State]>,
    shard: &Shard<'_>,
) -> Result<(), IndexError> {
    if !is_in(aggs) {
        return Ok(());
    }
    stop::check()?;
    let mut each: Vec<Vec<&mut State>> = aggs.iter().map(|_| Vec::new()).collect();
    for states in states {
        for (all, state) in each.iter_mut().zip(states) {
            all.push(state);
        }
    }
    for ((agg, plan), mut states) in aggs.iter().zip(plans).zip(each) {
        if matches!(agg.kind, AggKind::Joined(_)) {
            lead(agg, plan, &mut states, shard)?;
            let buckets = states.iter_mut().flat_map(|state| state.buckets_mut());
            let inside = buckets.map(|bucket| &mut *bucket.subs).collect();
            leaves::settle(&agg.subs, &plan.subs, inside, shard)?;
            for state in states {
                for bucket in state.buckets_mut() {
                    finish(&agg.subs, &plan.subs, &mut bucket.subs, shard)?;
                }
            }
        } else {
            let buckets = states.into_iter().flat_map(|state| state.buckets_mut());
            let inside = buckets.map(|bucket| &mut *bucket.subs).collect();
            settle(&agg.subs, &plan.subs, inside, shard)?;
        }
    }
    Ok(())
}

/// Makes of the documents found for `agg` in each of `states` the bucket of those they lead to.
fn lead(
    agg: &Agg,
    plan: &Plan,
    states: &mut [&mut State],
    shard: &Shard<'_>,
) -> Result<(), IndexError> {
    let mut found = Pairs::new(shard.ctx.searcher.segment_readers().len());
    for (place, state) in (0..).zip(states.iter_mut()) {
        let bucket = State::Ranges(vec![Bucket::new(&agg.subs, true)]);
        if let State::Joined(docs) = std::mem::replace(&mut **state, bucket) {
            found.add(place, &docs);
        }
    }
    let Some(way) = plan.way.as_deref().filter(|_| !found.is_empty()) else {
        return Ok(());
    };
    let mut buckets: Vec<&mut Bucket> = states
        .iter_mut()
        .filter_map(|state| state.buckets_mut().next())
        .collect();
    let mut ids = Ids::of(shard.ctx.searcher, &way.ids, found.len())?;
    let links = links(&found, way, &mut ids, shard)?;
    let inside = Aggregating::new(&agg.subs, &plan.subs, shard.charge)
        .numbered(shard.bases)
        .on(shard.meta, shard.ctx)?;
    let others = related::with_ids(
        shard.ctx,
        (&way.field, &way.ids),
        &way.to,
        (&ids, &|number| !links.of(number).is_empty()),
    )?;
    let mut at = None;
    related::each(shard.ctx, &others, false, &mut |segment, docs, _| {
        let reader = shard.ctx.searcher.segment_reader(segment);
        let numbers = ids.known((segment, reader), &way.ids, docs)?;
        let led = docs.iter().zip(numbers);
        let led = led.filter_map(|(doc, number)| Some((*doc, links.of(number?))));
        let led: Vec<(DocId, &[u32])> = led.filter(|(_, places)| !places.is_empty()).collect();
        let (_, inside) = match at.take() {
            Some((open, inside)) if open == segment => at.insert((open, inside)),
            _ => at.insert((segment, inside.many(segment, reader)?)),
        };
        for led in led.chunks(inside.most()) {
            let docs: Vec<DocId> = led.iter().map(|(doc, _)| *doc).collect();
            inside.take(&docs)?;
            let led = if buckets.len() == 1 {
                Grouped::one(docs.iter().copied())
            } else {
                Grouped::new(buckets.len(), || {
                    let led = led.iter();
                    led.flat_map(|(doc, places)| places.iter().map(move |place| (*place, *doc)))
                })
            };
            for (place, bucket) in (0..).zip(&mut buckets) {
                let docs = led.of(place);
                if !docs.is_empty() {
                    bucket.count += u64::try_from(docs.len()).unwrap_or(u64::MAX);
                    inside.add_to(&mut bucket.subs, docs)?;
                }
            }
        }
        Ok(())
    })
}

/// The documents of each segment that were found, each with the place of its bucket.
struct Pairs(Vec<(Vec<DocId>, Vec<u32>)>);

impl Pairs {
    fn new(segments: usize) -> Self {
        Self(vec![<(Vec<DocId>, Vec<u32>)>::default(); segments])
    }

    fn add(&mut self, place: u32, found: &Found) {
        breaker::grew(size_of_val(&*found.0));
        for (segment, doc) in &found.0 {
            if let Some((docs, places)) = self.0.get_mut(*segment as usize) {
                docs.push(*doc);
                places.push(place);
            }
        }
    }

    fn len(&self) -> usize {
        self.0.iter().map(|(docs, _)| docs.len()).sum()
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The places of the buckets that hold a document with each id, each once, by the number that the id gets in `ids`.
fn links(
    found: &Pairs,
    way: &Way,
    ids: &mut Ids,
    shard: &Shard<'_>,
) -> Result<Grouped, IndexError> {
    let mut numbers = Vec::with_capacity(found.0.len());
    breaker::grew(found.len() * size_of::<Option<u32>>());
    for (segment, (docs, _)) in (0..).zip(&found.0) {
        let reader = shard.ctx.searcher.segment_reader(segment);
        numbers.push(if docs.is_empty() {
            Vec::new()
        } else {
            ids.numbered((segment, reader), &way.ids, docs)?
        });
    }
    breaker::grew(ids.len() * size_of::<usize>() + found.len() * size_of::<u32>());
    shard.charge.check("aggregations")?;
    let mut links = Grouped::new(ids.len(), || {
        let segments = numbers.iter().zip(&found.0);
        segments.flat_map(|(numbers, (_, places))| {
            let placed = numbers.iter().zip(places);
            placed.filter_map(|(number, place)| Some(((*number)?, *place)))
        })
    });
    links.once();
    Ok(links)
}
