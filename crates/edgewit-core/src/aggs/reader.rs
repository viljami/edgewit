//! One aggregation's view of one segment: the columns it reads, opened once, buffers reused from document to
//! document, and for bucket aggregations the rule that maps a value to its slot (see [`super::keyed`]).

use std::{cell::RefCell, sync::Arc};

use tantivy::{
    DocId, SegmentOrdinal, SegmentReader,
    columnar::{Cardinality, Column},
};

use super::late::Documents;
use super::{
    filter::Matching,
    histogram::limits::Span as Limits,
    include::Accept,
    joined::Relations,
    marks::Marks,
    objects::{Source, Step},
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

use crate::search::column::{
    Columns, Keywords,
    spans::{self, FINE, Span},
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
    /// The scores of the block, for a sampler.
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

    /// Fills `slots` with the distinct slots of `doc`, in order. False when this reader has no slots, `doc` has no
    /// values, or a value falls outside the segment's slots: then the values must be read instead.
    pub fn read_slots(&mut self, plan: &Plan, doc: DocId) -> bool {
        self.slots.clear();
        match self.slotting {
            Slotting::None => return false,
            Slotting::Ordinals { .. } => {
                let Some(column) = self.columns.only_text() else {
                    return false;
                };
                for ord in column.term_ords(doc) {
                    let (Ok(slot), Ok(raw)) = (usize::try_from(ord), i64::try_from(ord)) else {
                        return false;
                    };
                    self.slots.push((slot, raw));
                }
            }
            Slotting::Numbers { rule, base, count } => {
                let Some(column) = self.columns.only_i64() else {
                    return false;
                };
                for x in column.values_for_doc(doc) {
                    match usize::try_from(rule.index(x).saturating_sub(base)) {
                        Ok(slot) if slot < count => self.slots.push((slot, x)),
                        _ => return false,
                    }
                }
            }
        }
        if self.slots.len() > 1 {
            self.slots.sort_unstable_by_key(|(slot, _)| *slot);
            self.slots.dedup_by_key(|(slot, _)| *slot);
        }
        let has_values = !self.slots.is_empty();
        if let Some(accept) = &plan.accept {
            let mut slots = std::mem::take(&mut self.slots);
            slots.retain(|&(slot, raw)| self.picks(accept, slot, raw));
            self.slots = slots;
        }
        has_values
    }

    /// Whether the value or ordinal `raw`, in `slot`, gets a bucket.
    fn picks(&mut self, accept: &Accept, slot: usize, raw: i64) -> bool {
        if !matches!(self.slotting, Slotting::Ordinals { .. }) {
            return accept.takes(&Key::Long(raw));
        }
        if self.picked.is_empty() {
            self.picked.resize(self.slot_count(), None);
        }
        if let Some(known) = self.picked[slot] {
            return known;
        }
        let takes = accept.takes(&Key::Text(self.text(raw)));
        self.picked[slot] = Some(takes);
        takes
    }

    /// Fills `slots` with the slot of each of `docs`, in order, reading the column a block at a time. False when
    /// this reader has no slots, the column may hold several values per document, or a document has no value or
    /// one outside the segment's slots: then each document must be read alone.
    pub fn block_slots(&mut self, docs: &[DocId]) -> bool {
        self.slots.clear();
        if self.picks {
            return false;
        }
        match self.slotting {
            Slotting::None => false,
            Slotting::Ordinals { .. } => {
                let Some(column) = self
                    .columns
                    .only_text()
                    .map(Keywords::ords)
                    .filter(|c| single(c))
                else {
                    return false;
                };
                self.ords.clear();
                self.ords.resize(docs.len(), None);
                column.first_vals(docs, &mut self.ords);
                for ord in &self.ords {
                    let Some((Ok(slot), Ok(raw))) =
                        ord.map(|ord| (usize::try_from(ord), i64::try_from(ord)))
                    else {
                        return false;
                    };
                    self.slots.push((slot, raw));
                }
                true
            }
            Slotting::Numbers { rule, base, count } => {
                let Some(column) = self.columns.only_i64().filter(|column| single(column)) else {
                    return false;
                };
                self.firsts.clear();
                self.firsts.resize(docs.len(), None);
                column.first_vals(docs, &mut self.firsts);
                // Neighbouring documents mostly share a bucket: the last one's values skip the division.
                let mut last: Option<(i64, i64, usize)> = None;
                for x in &self.firsts {
                    let Some(x) = *x else {
                        return false;
                    };
                    if let Some((low, high, slot)) = last
                        && low <= x
                        && x <= high
                    {
                        self.slots.push((slot, x));
                        continue;
                    }
                    let index = rule.index(x);
                    match usize::try_from(index.saturating_sub(base)) {
                        Ok(slot) if slot < count => {
                            last = rule.span(index).map(|(low, high)| (low, high, slot));
                            self.slots.push((slot, x));
                        }
                        _ => return false,
                    }
                }
                true
            }
        }
    }

    /// Counts `docs` per slot in `tally`, noting each slot reached in `touched`, when the column holds one
    /// whole number in every document and each falls in the segment's slots. False otherwise, with nothing
    /// counted: then the documents must be read another way.
    pub fn tally_block(&mut self, docs: &[DocId]) -> bool {
        self.touched.clear();
        if self.picks {
            return false;
        }
        let Slotting::Numbers { rule, base, count } = self.slotting else {
            return false;
        };
        let Some(column) = self
            .columns
            .only_i64()
            .filter(|column| column.get_cardinality() == Cardinality::Full)
        else {
            return false;
        };
        self.raws.clear();
        self.raws.resize(docs.len(), 0);
        column.values.get_vals(docs, &mut self.raws);
        self.tally.resize(count, 0);
        // Neighbouring documents mostly share a bucket: the last one's values skip the division. A `terms`
        // value is its own index, so it skips that test too.
        let identity = matches!(rule, Rule::Identity);
        let mut last: Option<(i64, i64, usize)> = None;
        for &x in &self.raws {
            let slot = match last {
                _ if identity => match x.checked_sub(base).map(usize::try_from) {
                    Some(Ok(slot)) if slot < count => slot,
                    _ => {
                        return self.untally();
                    }
                },
                Some((low, high, slot)) if low <= x && x <= high => slot,
                _ => {
                    let index = rule.index(x);
                    match usize::try_from(index.saturating_sub(base)) {
                        Ok(slot) if slot < count => {
                            last = rule.span(index).map(|(low, high)| (low, high, slot));
                            slot
                        }
                        _ => {
                            return self.untally();
                        }
                    }
                }
            };
            if self.tally[slot] == 0 {
                self.touched.push((slot, x));
            }
            self.tally[slot] += 1;
        }
        true
    }

    /// Takes back the counts of a block that [`Self::tally_block`] gave up on; always false.
    fn untally(&mut self) -> bool {
        for (slot, _) in self.touched.drain(..) {
            self.tally[slot] = 0;
        }
        false
    }

    /// The slot of every one of `docs`, and a value in it, when the blocks of the segment they lie in hold values
    /// that all fall in one bucket (see [`spans`]): then no value needs reading.
    #[must_use]
    pub fn block_slot(&self, docs: &[DocId]) -> Option<(usize, i64)> {
        let (Slotting::Numbers { rule, base, count }, Some(spans)) = (self.slotting, &self.spans)
        else {
            return None;
        };
        if self.picks {
            return None;
        }
        let (&first, &last) = (docs.first()?, docs.last()?);
        // Sorted, so every one of `docs` lies in the spans from the first's to the last's; spans exist only for
        // columns with a value in every document.
        let from = usize::try_from(first / FINE).ok()?;
        let to = usize::try_from(last / FINE).ok()?;
        let mut low = i64::MAX;
        let mut index = None;
        for span in spans.get(from..=to)? {
            let (span_low, span_high) = span.values.filter(|_| !span.missing)?;
            let span_index = rule.index(span_low);
            if rule.index(span_high) != span_index || index.is_some_and(|index| index != span_index)
            {
                return None;
            }
            index = Some(span_index);
            low = low.min(span_low);
        }
        let index = index?;
        let slot = usize::try_from(index.saturating_sub(base))
            .ok()
            .filter(|slot| *slot < count)?;
        Some((slot, low))
    }

    /// The first values of `docs`, one per document, when the path holds whole numbers alone and at most one per
    /// document.
    pub fn block_numbers(&mut self, docs: &[DocId]) -> Option<&[Option<i64>]> {
        let column = self.columns.only_i64().filter(|column| single(column))?;
        self.firsts.clear();
        self.firsts.resize(docs.len(), None);
        column.first_vals(docs, &mut self.firsts);
        Some(&self.firsts)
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

mod known;
mod leaf;
mod slotting;
pub mod texts;

#[cfg(test)]
mod tests;
