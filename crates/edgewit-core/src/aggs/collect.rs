//! The collector that aggregates a shard's matches as the query finds them: each segment's matches go to the
//! aggregations a block of [`BLOCK`] at a time, segment after segment in order, so no list of every match is built
//! first. A search over millions of documents keeps one block in memory instead of four bytes per match, and the
//! states see the same documents in the same blocks and order as before, so sums and digests come out the same.

use std::{
    ops::Range,
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use tantivy::{
    COLLECT_BLOCK_BUFFER_LEN, DocId, DocSet, Score, Searcher, SegmentOrdinal, SegmentReader,
    TERMINATED,
    collector::{Collector, SegmentCollector},
    query::Weight,
};

use super::{
    Agg,
    block::{self, BLOCK},
    clocks::{COLLECT, Clocks, OPEN},
    computed, filter, late, leaves, nested,
    objects::{self, Chosen, Level, Source, places},
    plan::Plan,
    reader::Reader,
    request::AggKind,
    sample::{self, Scored},
    significant::text,
    state::State,
    tally, weighted,
};
use crate::{
    breaker::Charge, catalog::IndexMeta, error::IndexError, search::compile::Context, stop,
};

mod many;

pub use many::Many;

/// One shard's states, or why the search must stop once its memory passed the node's limit.
type Shared = Arc<Mutex<Result<Vec<State>, IndexError>>>;

/// Aggregates the matches into one shard's states, and counts them. A clone shares the states.
#[derive(Clone)]
pub struct Aggregating {
    aggs: Arc<[Agg]>,
    plans: Arc<[Plan]>,
    states: Shared,
    charge: Arc<Charge>,
    every: bool,
    /// The shard, when an aggregation reads objects of it.
    source: Option<Arc<Source>>,
    /// The queries of each aggregation and of those inside it.
    weights: Arc<Weights>,
    /// The aggregations that take part: those of the search's matches, or the `global` ones, which come last.
    part: Range<usize>,
    /// With `profile`, what times each aggregation.
    clocks: Option<Arc<Clocks>>,
    /// Which of the outermost only count at first ([`late`]).
    late: Arc<[bool]>,
    /// For a sampler, or a script that asks for the score, where the documents of each segment start in the order they were written in.
    bases: Option<Arc<Vec<u64>>>,
}

type Weights = Vec<Vec<Box<dyn Weight>>>;

impl Aggregating {
    #[must_use]
    pub fn new(aggs: &[Agg], plans: &[Plan], charge: &Arc<Charge>) -> Self {
        Self {
            aggs: Arc::from(aggs),
            plans: Arc::from(plans),
            states: Arc::new(Mutex::new(Ok(State::all(aggs, true)))),
            charge: Arc::clone(charge),
            every: false,
            source: None,
            weights: Arc::default(),
            part: 0..globals_at(aggs),
            clocks: None,
            late: Arc::default(),
            bases: None,
        }
    }

    /// With the `bases` of the shard's segments ([`crate::shard::Shard::bases`]), which a sampler breaks ties by. Then, and when a
    /// script asks for them, matches have scores.
    #[must_use]
    pub fn numbered(mut self, bases: &Arc<Vec<u64>>) -> Self {
        let is_scored = sample::is_in(&self.aggs) || computed::needs_score(&self.plans);
        self.bases = is_scored.then(|| Arc::clone(bases));
        self
    }

    /// For a search with one shard, that of `searcher`, whose buckets become the answer as they are.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn alone(mut self, searcher: &Searcher) -> Result<Self, IndexError> {
        let which = late::which(&self.aggs, &self.plans, searcher);
        self.late = Arc::from(which.map_err(std::io::Error::other)?);
        Ok(self)
    }

    /// With `clocks` on the aggregations, which then run one after the other and share no work.
    #[must_use]
    pub fn timed(mut self, clocks: Option<&Arc<Clocks>>) -> Self {
        self.clocks = clocks.cloned();
        self
    }

    /// For aggregations that may have queries or read the objects of the shard of `ctx`, an index of `meta`.
    ///
    /// # Errors
    ///
    /// Those of the queries.
    pub fn on(mut self, meta: &IndexMeta, ctx: &Context<'_>) -> Result<Self, IndexError> {
        self.source = (nested::is_in(&self.aggs) || text::is_in(&self.aggs))
            .then(|| Arc::new(Source::new(meta, ctx)));
        let weights = self.aggs.iter();
        let weights = weights.map(|agg| filter::compile(std::slice::from_ref(agg), ctx));
        self.weights = Arc::new(weights.collect::<Result<_, _>>()?);
        Ok(self)
    }

    /// The `global` aggregations, which collect every document in a search of their own; `None` without any.
    #[must_use]
    pub fn globals(&self) -> Option<Self> {
        let part = globals_at(&self.aggs)..self.aggs.len();
        (!part.is_empty()).then(|| Self {
            part,
            every: false,
            ..self.clone()
        })
    }

    /// For a query that matches every document: each segment's documents are then taken a block at a time by
    /// number, without running the query.
    #[must_use]
    pub fn every(mut self) -> Self {
        self.every = true;
        self
    }

    /// For documents of `segment` that go to many buckets.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn many(
        &self,
        segment: SegmentOrdinal,
        reader: &SegmentReader,
    ) -> Result<Many, IndexError> {
        let mut open = self.for_segment(segment, reader);
        if let Ok(open) = &mut open {
            // These count for the states of one bucket only.
            tally::end(&mut open.readers);
            leaves::start_with(&self.aggs, &self.plans, &mut open.readers);
        }
        Ok(Many::new(open.map_err(std::io::Error::other)?))
    }

    /// The shard's states, once the search has run.
    ///
    /// # Errors
    ///
    /// `circuit_breaking_exception` when they passed the memory searches may use, and that of [`weighted::check`].
    pub fn states(&self) -> Result<Vec<State>, IndexError> {
        let states = std::mem::replace(
            &mut *self.states.lock().unwrap_or_else(PoisonError::into_inner),
            Ok(Vec::new()),
        )?;
        weighted::check(&self.aggs, &states)?;
        Ok(states)
    }
}

/// Where the `global` aggregations of `aggs` start (`top_hits::strip`).
fn globals_at(aggs: &[Agg]) -> usize {
    let is_global = |agg: &Agg| matches!(agg.kind, AggKind::Global);
    aggs.iter().position(is_global).unwrap_or(aggs.len())
}

/// One segment's aggregation: its column readers and the block of matches not yet added.
pub struct SegmentAggregating {
    aggs: Arc<[Agg]>,
    plans: Arc<[Plan]>,
    states: Shared,
    charge: Arc<Charge>,
    part: Range<usize>,
    clocks: Option<Arc<Clocks>>,
    /// Those of `part`.
    readers: Vec<Reader>,
    /// The segment, and its shard, for the aggregations that read objects.
    objects: Option<(Arc<Source>, Arc<Level>)>,
    docs: Vec<DocId>,
    /// The scores of `docs`, and where the segment's documents start ([`sample::Scored`]), for a sampler. Those that no
    /// query scores have none.
    scores: Option<(Vec<Score>, u64)>,
    count: u64,
}

impl SegmentAggregating {
    /// Gives the aggregations inside the only one, a `nested`, no objects but `chosen`.
    pub(super) fn choose(&mut self, chosen: Chosen) {
        if let Some(reader) = self.readers.first_mut() {
            reader.chosen = Some(chosen);
        }
    }

    /// Takes `found`, matches in order, copying them into the block a run at a time.
    fn add(&mut self, mut found: &[DocId]) {
        while !found.is_empty() && !stop::late() {
            let take = (BLOCK - self.docs.len()).min(found.len());
            self.docs.extend_from_slice(&found[..take]);
            self.count += u64::try_from(take).unwrap_or(u64::MAX);
            found = &found[take..];
            if self.docs.len() == BLOCK {
                self.flush();
                if stop::now() {
                    break;
                }
            }
        }
    }

    /// Adds every live document of the segment, a block at a time.
    fn every(&mut self, reader: &SegmentReader) {
        let alive = reader.alive_bitset();
        let step = DocId::try_from(BLOCK).unwrap_or(DocId::MAX);
        let mut start = 0;
        let mut stopped = false;
        while start < reader.max_doc() && !stopped {
            let end = reader.max_doc().min(start.saturating_add(step));
            match alive {
                None => self.docs.extend(start..end),
                Some(alive) => self
                    .docs
                    .extend((start..end).filter(|&doc| alive.is_alive(doc))),
            }
            self.count += u64::try_from(self.docs.len()).unwrap_or(u64::MAX);
            self.flush();
            start = end;
            stopped = start < reader.max_doc() && stop::now();
        }
    }

    /// Adds the block of matches held to the states, unless they passed the memory searches may use.
    fn flush(&mut self) {
        if self.docs.is_empty() {
            return;
        }
        let scored = self.scores.as_mut().map(|(scores, base)| {
            let mut scores = std::mem::take(scores);
            scores.resize(self.docs.len(), 1.0);
            let (docs, base) = (self.docs.clone(), *base);
            Arc::new(Scored { docs, scores, base })
        });
        let mut shared = self.states.lock().unwrap_or_else(PoisonError::into_inner);
        if let Ok(states) = &mut *shared {
            let read = match &self.clocks {
                None => Block {
                    aggs: &self.aggs[self.part.clone()],
                    plans: &self.plans[self.part.clone()],
                    objects: self.objects.as_ref(),
                    docs: &self.docs,
                    scored: scored.as_ref(),
                }
                .collect(&mut self.readers, &mut states[self.part.clone()]),
                Some(clocks) => {
                    let mut readers = self.readers.iter_mut();
                    self.part.clone().try_for_each(|agg| {
                        let reader = readers.next().map_or(&mut [][..], std::slice::from_mut);
                        let block = Block {
                            aggs: &self.aggs[agg..=agg],
                            plans: &self.plans[agg..=agg],
                            objects: self.objects.as_ref(),
                            docs: &self.docs,
                            scored: scored.as_ref(),
                        };
                        let started = Instant::now();
                        let read = block.collect(reader, &mut states[agg..=agg]);
                        let docs = u64::try_from(self.docs.len()).unwrap_or(u64::MAX);
                        clocks.on(agg).add(COLLECT, started.elapsed(), docs);
                        read
                    })
                }
            };
            if let Err(error) = read.and_then(|()| self.charge.check("aggregations")) {
                // Nobody reads the states any more: this gives their memory back at once.
                *shared = Err(error);
            }
        }
        self.docs.clear();
    }
}

/// Matches of one segment, for some of its aggregations.
struct Block<'a> {
    aggs: &'a [Agg],
    plans: &'a [Plan],
    objects: Option<&'a (Arc<Source>, Arc<Level>)>,
    docs: &'a [DocId],
    scored: Option<&'a Arc<Scored>>,
}

impl Block<'_> {
    fn collect(&self, readers: &mut [Reader], states: &mut [State]) -> Result<(), IndexError> {
        let read = self.prepare(readers);
        if read.is_ok() && !stop::late() {
            block::collect(self.aggs, self.plans, readers, states, self.docs);
        }
        objects::forget(readers);
        read
    }

    /// Lets `readers` read what they need for the whole block.
    fn prepare(&self, readers: &mut [Reader]) -> Result<(), IndexError> {
        let (aggs, plans, docs) = (self.aggs, self.plans, self.docs);
        filter::mark(aggs, readers, docs);
        if stop::late() {
            return Ok(());
        }
        if let Some(scored) = self.scored {
            sample::mark(aggs, readers, scored);
            computed::mark(readers, scored);
        }
        self.objects.map_or(Ok(()), |(source, level)| {
            text::prepare(aggs, readers, source);
            objects::prepare(aggs, plans, readers, source, level, docs)?;
            places::mark(aggs, readers, None, self.scored);
            Ok(())
        })
    }
}

impl Collector for Aggregating {
    /// How many documents matched.
    type Fruit = u64;
    type Child = SegmentAggregating;

    fn for_segment(
        &self,
        segment: SegmentOrdinal,
        reader: &SegmentReader,
    ) -> tantivy::Result<SegmentAggregating> {
        let open = |part: Range<usize>| {
            let (aggs, plans) = (&self.aggs[part.clone()], &self.plans[part.clone()]);
            let mut readers = Reader::open(aggs, plans, reader, segment, true)?;
            let weights = self.weights.iter().skip(part.start).take(aggs.len());
            filter::open(aggs, &mut readers, &mut weights.flatten(), reader)?;
            tally::start(aggs, &mut readers);
            leaves::start(aggs, plans, &mut readers);
            let late = self.late.get(part).unwrap_or_default();
            late::start(late, &mut readers, reader.max_doc());
            Ok::<_, tantivy::TantivyError>(readers)
        };
        let mut readers = match &self.clocks {
            None => open(self.part.clone())?,
            Some(clocks) => {
                let each = self.part.clone();
                let each = each.map(|agg| clocks.on(agg).time(OPEN, || open(agg..agg + 1)));
                let each: Vec<Vec<Reader>> = each.collect::<tantivy::Result<_>>()?;
                each.into_iter().flatten().collect()
            }
        };
        let objects = self.source.as_ref();
        let objects =
            objects.map(|source| (Arc::clone(source), Arc::new(Level::root(reader, segment))));
        if let Some((source, level)) = &objects {
            let part = self.part.clone();
            let (aggs, plans) = (&self.aggs[part.clone()], &self.plans[part]);
            objects::kept::open(aggs, plans, &mut readers, source, level, reader)?;
        }
        Ok(SegmentAggregating {
            aggs: Arc::clone(&self.aggs),
            plans: Arc::clone(&self.plans),
            states: Arc::clone(&self.states),
            charge: Arc::clone(&self.charge),
            part: self.part.clone(),
            clocks: self.clocks.clone(),
            readers,
            objects,
            docs: Vec::with_capacity(BLOCK),
            scores: self.bases.as_ref().map(|bases| {
                let base = bases.get(segment as usize).copied();
                (Vec::with_capacity(BLOCK), base.unwrap_or_default())
            }),
            count: 0,
        })
    }

    fn requires_scoring(&self) -> bool {
        self.bases.is_some()
    }

    /// Takes the matches a block at a time, as the query finds them, rather than one call per document, and stops
    /// once the search is late.
    fn collect_segment(
        &self,
        weight: &dyn Weight,
        segment: SegmentOrdinal,
        reader: &SegmentReader,
    ) -> tantivy::Result<u64> {
        if segment > 0 && stop::now() {
            return Ok(0);
        }
        let mut child = self.for_segment(segment, reader)?;
        if self.every {
            child.every(reader);
            return Ok(child.harvest());
        }
        let alive = reader.alive_bitset();
        let mut scorer = weight.scorer(reader, 1.0)?;
        if child.scores.is_some() {
            while scorer.doc() != TERMINATED && !stop::late() {
                let doc = scorer.doc();
                if alive.is_none_or(|alive| alive.is_alive(doc)) {
                    child.collect(doc, scorer.score());
                }
                scorer.advance();
            }
            return Ok(child.harvest());
        }
        let mut found = [0; COLLECT_BLOCK_BUFFER_LEN];
        while !stop::late() {
            let count = scorer.fill_buffer(&mut found);
            if stop::late() {
                // What a query found as it stopped may be wrong.
                break;
            }
            match alive {
                None => child.add(&found[..count]),
                Some(alive) => {
                    for &doc in found[..count].iter().filter(|&&doc| alive.is_alive(doc)) {
                        child.add(&[doc]);
                    }
                }
            }
            if count < found.len() {
                break;
            }
        }
        Ok(child.harvest())
    }

    fn merge_fruits(&self, counts: Vec<u64>) -> tantivy::Result<u64> {
        Ok(counts.iter().sum())
    }
}

impl SegmentCollector for SegmentAggregating {
    type Fruit = u64;

    fn collect(&mut self, doc: DocId, score: Score) {
        if let Some((scores, _)) = &mut self.scores {
            scores.push(score);
        }
        self.add(&[doc]);
    }

    fn harvest(mut self) -> u64 {
        self.flush();
        let mut shared = self.states.lock().unwrap_or_else(PoisonError::into_inner);
        if let Ok(states) = &mut *shared {
            tally::settle(&mut self.readers, &mut states[self.part.clone()]);
            late::keep(&mut self.readers, &mut states[self.part.clone()]);
            if let Err(error) = self.charge.check("aggregations") {
                *shared = Err(error);
            }
        }
        drop(shared);
        self.count
    }
}
