//! One aggregation's view of one segment: the columns it reads, opened once, buffers reused from document to
//! document, and for bucket aggregations the rule that maps a value to its slot (see [`super::keyed`]).

use std::{cell::RefCell, sync::Arc};

use tantivy::{
    DocId, SegmentOrdinal, SegmentReader,
    columnar::{Cardinality, Column},
};

use super::late::Documents;
use super::{
    computed::{self, On},
    filter::Matching,
    histogram::limits::Span as Limits,
    joined::Relations,
    marks::Marks,
    objects::{Chosen, Level, Source, Step},
    plan::Plan,
    request::{Agg, AggKind},
    sample::Scored,
    state::bucket_key,
    tally::Tally,
    values::{Key, Typed, Val},
};
use known::Known;
use slotting::{Rule, Slotting, slotting};
use texts::Texts;

use crate::search::{
    column::{
        Columns,
        spans::{self, Span},
    },
    scripted::{OnSegment, Scripted},
};

/// One aggregation's columns in a segment, and those of the aggregations nested in it.
pub struct Reader {
    pub segment: SegmentOrdinal,
    pub columns: Columns,
    slotting: Slotting,
    /// The document's values, for aggregations without slots.
    pub values: Vec<Val>,
    /// What the column's texts are, by their ordinals.
    pub known: Known,
    /// The document's slots and the value or ordinal each came from.
    pub slots: Vec<(usize, i64)>,
    /// Documents counted per slot while a block is added, zero between blocks.
    pub tally: Vec<u64>,
    /// A block's slots, when the values are only counted while the search runs ([`super::leaves`]).
    pub leaves: Option<Vec<u32>>,
    /// The documents that were counted, when they are read again ([`super::late`]).
    pub documents: Option<Documents>,
    /// Counts for the whole segment, when it has any ([`super::tally`]).
    pub whole: Option<Tally>,
    /// The slots a counted block reached, in the order it first reached them, each with a value in it.
    pub touched: Vec<(usize, i64)>,
    /// A block's first values, one per document.
    firsts: Vec<Option<i64>>,
    /// A block's values, for a column with one in every document.
    raws: Vec<i64>,
    ords: Vec<Option<u64>>,
    /// The text of each ordinal a bucket was made for.
    texts: RefCell<Texts>,
    /// The column's spans (see [`spans`]), when whole blocks of documents may share a bucket.
    spans: Option<Arc<Vec<Span>>>,
    /// Whether a `reverse_nested` is inside, which must see all of a document's objects in a bucket at once.
    pub gathers: bool,
    /// The queries of a `filter` or `filters` (`filter::open`).
    pub matching: Vec<Matching>,
    /// Which documents of the last block meet its conditions.
    pub marks: Marks,
    /// Whether only some values get a bucket (`include`, `exclude`, `hard_bounds`).
    picks: bool,
    /// Whether each ordinal gets one, once known.
    picked: Vec<Option<bool>>,
    /// Whether `subs` are open for the whole segment, for `nested` and `reverse_nested` (`objects::kept`).
    pub is_kept: bool,
    /// The way to the documents of `subs`, for `nested` and `reverse_nested`.
    pub steps: Vec<Step>,
    /// The objects it runs on, when it does not run on documents, for what reads the documents they are in.
    pub level: Option<Arc<Level>>,
    /// For a `nested`, the only objects that its aggregations get.
    pub chosen: Option<Chosen>,
    /// The script that gives the values, and that of a `scripted_metric`.
    pub computed: Option<On>,
    pub metric: Option<OnSegment>,
    /// The scores of the block, for a sampler and for scripts.
    pub scored: Option<Arc<Scored>>,
    /// Which documents a `children` or `parent` starts from.
    pub relations: Option<Relations>,
    /// Where the texts of a `significant_text` are.
    pub source: Option<Arc<Source>>,
    /// Empty for a sampler, a `children` and a `parent`, and for `nested` and `reverse_nested` until their objects are read (`objects::prepare`).
    pub subs: Vec<Reader>,
}

impl Reader {
    /// The readers of `aggs`, resolved as `plans`, in segment `segment` of `reader`, which is `lasting` unless it is in
    /// memory for this search.
    ///
    /// # Errors
    ///
    /// Any tantivy failure opening a column.
    pub fn open(
        aggs: &[Agg],
        plans: &[Plan],
        reader: &SegmentReader,
        segment: SegmentOrdinal,
        lasting: bool,
    ) -> tantivy::Result<Vec<Self>> {
        let mut readers = Self::open_on(aggs, plans, &|plan| plan.columns(reader), segment)?;
        Self::settle(&mut readers, plans, reader, lasting)?;
        if lasting {
            let on = |script: &Scripted| script.on_documents(reader);
            computed::open(plans, &mut readers, &on, &|plan| plan.stored(reader))?;
        }
        Ok(readers)
    }

    /// The readers of `aggs`, resolved as `plans`, on documents or objects whose values `columns` gives. `segment` tells
    /// them from others.
    ///
    /// # Errors
    ///
    /// Those of `columns`.
    pub fn open_on(
        aggs: &[Agg],
        plans: &[Plan],
        columns: &dyn Fn(&Plan) -> tantivy::Result<Columns>,
        segment: SegmentOrdinal,
    ) -> tantivy::Result<Vec<Self>> {
        let readers = aggs.iter().zip(plans).map(|(agg, plan)| {
            let subs = if super::nested::is_apart(&agg.kind) {
                Vec::new()
            } else {
                Self::open_on(&agg.subs, &plan.subs, columns, segment)?
            };
            Ok(Self::new(agg, plan, columns(plan)?, segment, subs))
        });
        readers.collect()
    }

    fn new(
        agg: &Agg,
        plan: &Plan,
        columns: Columns,
        segment: SegmentOrdinal,
        subs: Vec<Self>,
    ) -> Self {
        Self {
            segment,
            slotting: slotting(agg, &plan.typed, &columns),
            known: Known::of(agg, plan, columns.only_text()),
            spans: None,
            columns,
            values: Vec::new(),
            slots: Vec::new(),
            tally: Vec::new(),
            leaves: None,
            documents: None,
            whole: None,
            touched: Vec::new(),
            firsts: Vec::new(),
            raws: Vec::new(),
            ords: Vec::new(),
            texts: RefCell::default(),
            gathers: super::nested::has_reverse(&agg.subs),
            matching: Vec::new(),
            marks: Marks::default(),
            picks: plan.accept.is_some() || !plan.hard.is_open(),
            picked: Vec::new(),
            is_kept: false,
            steps: Vec::new(),
            level: None,
            chosen: None,
            computed: None,
            metric: None,
            scored: None,
            relations: None,
            source: None,
            subs,
        }
    }

    /// Gives `readers`, those of `plans`, what only a segment has: its relations, and when it is `lasting` its spans.
    fn settle(
        readers: &mut [Self],
        plans: &[Plan],
        segment: &SegmentReader,
        lasting: bool,
    ) -> tantivy::Result<()> {
        for (reader, plan) in readers.iter_mut().zip(plans) {
            if let (Slotting::Numbers { rule, .. }, Some(column)) =
                (reader.slotting, reader.columns.only_i64())
                && lasting
                && !matches!(rule, Rule::Identity)
                && column.get_cardinality() == Cardinality::Full
            {
                reader.spans = Some(spans::fine(segment, &plan.path, column));
            }
            if let Some(way) = &plan.way {
                reader.relations = Relations::open(segment, way)?;
            }
            Self::settle(&mut reader.subs, &plan.subs, segment, lasting)?;
        }
        Ok(())
    }

    /// Fills `values` with the values of `doc`, or the `missing` value when it has none.
    pub fn read_values(&mut self, plan: &Plan, doc: DocId) {
        if let Some(computed) = &plan.computed {
            computed.read(self, plan, doc);
            plan.finish(&mut self.values);
            return;
        }
        let texts = self.columns.only_text();
        if self.known.read(plan, texts, doc, &mut self.values) {
            plan.finish(&mut self.values);
        } else if let (Typed::Keyword | Typed::Ip, Some(texts)) = (&plan.typed, texts)
            && self.texts.get_mut().read(texts, doc, &mut self.values)
        {
            plan.finish(&mut self.values);
        } else {
            plan.values(&self.columns, doc, &mut self.values);
        }
    }

    /// Whether one of `values` is in the range at `place` of `agg`.
    #[must_use]
    pub fn takes(&self, agg: &Agg, plan: &Plan, place: usize, values: &[Val]) -> bool {
        if let AggKind::IpRange(ranges) = &agg.kind {
            return self.known.takes(ranges, place, values);
        }
        plan.ranges.get(place).is_some_and(|&(from, to)| {
            let mut numbers = values.iter().filter_map(Val::number);
            numbers.any(|x| from.is_none_or(|from| x >= from) && to.is_none_or(|to| x < to))
        })
    }

    /// Whether each text of a keyword column gets a bucket.
    #[must_use]
    pub fn has_ordinals(&self) -> bool {
        matches!(self.slotting, Slotting::Ordinals { .. }) && !self.picks
    }

    /// How many slots this segment has (0 without slots).
    #[must_use]
    pub fn slot_count(&self) -> usize {
        match self.slotting {
            Slotting::None => 0,
            Slotting::Ordinals { count } | Slotting::Numbers { count, .. } => count,
        }
    }

    /// The text of ordinal `ord`.
    fn text(&self, ord: i64) -> Arc<str> {
        match (self.columns.only_text(), u64::try_from(ord)) {
            (Some(column), Ok(ord)) => self.texts.borrow_mut().get(column, ord),
            _ => "".into(),
        }
    }

    /// The bucket key of a slot's value or ordinal `raw`.
    #[must_use]
    pub fn key(&self, agg: &Agg, raw: i64) -> Key {
        if let Slotting::Ordinals { .. } = self.slotting {
            return Key::Text(self.text(raw));
        }
        bucket_key(agg, Limits::default(), &Val::Int(raw)).unwrap_or(Key::Long(raw))
    }
}

/// Whether a column holds at most one value per document.
fn single<T: PartialOrd + Copy + std::fmt::Debug + Send + Sync + 'static>(
    column: &Column<T>,
) -> bool {
    column.get_cardinality() != Cardinality::Multivalued
}

mod blocks;
mod known;
mod leaf;
mod slotting;
pub mod texts;

#[cfg(test)]
mod tests;
