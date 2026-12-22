//! One aggregation's view of one segment: the columns it reads, opened once, buffers reused from document to
//! document, and for bucket aggregations the rule that maps a value to its slot (see [`super::keyed`]).

use num_traits::AsPrimitive;
use std::{cell::RefCell, sync::Arc};

use tantivy::{
    DocId, SegmentOrdinal, SegmentReader,
    columnar::{Cardinality, Column},
};

use super::{
    calendar::{DAY, HOUR, MINUTE},
    keyed::MAX_SLOTS,
    objects::Step,
    plan::Plan,
    request::{Agg, AggKind, Calendar, Interval},
    state::bucket_key,
    values::{Key, Typed, Val, to_f64},
};
use crate::search::column::{
    Columns,
    spans::{self, FINE, Span},
};

/// How a number maps to its bucket's index, before the segment's smallest is taken away.
#[derive(Debug, Clone, Copy)]
enum Rule {
    /// `terms`: each value its own bucket.
    Identity,
    /// Buckets `width` wide, starting at `phase`.
    Width { phase: i64, width: i64 },
    /// A `histogram`'s floating-point buckets.
    Histogram { interval: f64, offset: f64 },
}

impl Rule {
    fn index(self, x: i64) -> i64 {
        match self {
            Self::Identity => x,
            Self::Width { phase, width } => x.saturating_sub(phase).div_euclid(width),
            Self::Histogram { interval, offset } => ((to_f64(x) - offset) / interval).floor().as_(),
        }
    }

    /// The smallest and largest values with bucket index `index`, when they are cheap to know.
    fn span(self, index: i64) -> Option<(i64, i64)> {
        match self {
            Self::Identity => Some((index, index)),
            Self::Width { phase, width } => {
                let low = index.checked_mul(width)?.checked_add(phase)?;
                Some((low, low.checked_add(width - 1)?))
            }
            Self::Histogram { .. } => None,
        }
    }
}

/// How a document's values map to slots in this segment.
#[derive(Debug, Clone, Copy)]
enum Slotting {
    None,
    /// A keyword column's ordinals.
    Ordinals {
        count: usize,
    },
    /// A whole-number column's values through `rule`, less `base`.
    Numbers {
        rule: Rule,
        base: i64,
        count: usize,
    },
}

/// One aggregation's columns in a segment, and those of the aggregations nested in it.
pub struct Reader {
    pub segment: SegmentOrdinal,
    pub columns: Columns,
    slotting: Slotting,
    /// The document's values, for aggregations without slots.
    pub values: Vec<Val>,
    /// The document's slots and the value or ordinal each came from.
    pub slots: Vec<(usize, i64)>,
    /// Documents counted per slot while a block is added, zero between blocks.
    pub tally: Vec<u64>,
    /// The slots a counted block reached, in the order it first reached them, each with a value in it.
    pub touched: Vec<(usize, i64)>,
    /// A block's first values, one per document.
    firsts: Vec<Option<i64>>,
    /// A block's values, for a column with one in every document.
    raws: Vec<i64>,
    ords: Vec<Option<u64>>,
    /// The text of each ordinal a bucket was made for.
    texts: RefCell<Vec<Option<Arc<str>>>>,
    /// The column's spans (see [`spans`]), when whole blocks of documents may share a bucket.
    spans: Option<Arc<Vec<Span>>>,
    /// Whether a `reverse_nested` is inside, which must see all of a document's objects in a bucket at once.
    pub gathers: bool,
    /// The way to the documents of `subs`, for `nested` and `reverse_nested`.
    pub steps: Vec<Step>,
    /// Empty for `nested` and `reverse_nested` until their objects are read (`objects::prepare`).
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
        aggs.iter()
            .zip(plans)
            .map(|(agg, plan)| {
                let columns = if plan.path.is_empty() {
                    Columns::default()
                } else {
                    Columns::open(reader, &plan.path)?
                };
                let slotting = slotting(agg, &plan.typed, &columns);
                let spans = match (slotting, columns.only_i64()) {
                    (Slotting::Numbers { rule, .. }, Some(column))
                        if lasting
                            && !matches!(rule, Rule::Identity)
                            && column.get_cardinality() == Cardinality::Full =>
                    {
                        Some(spans::fine(reader, &plan.path, column))
                    }
                    _ => None,
                };
                Ok(Self {
                    segment,
                    slotting,
                    spans,
                    columns,
                    values: Vec::new(),
                    slots: Vec::new(),
                    tally: Vec::new(),
                    touched: Vec::new(),
                    firsts: Vec::new(),
                    raws: Vec::new(),
                    ords: Vec::new(),
                    texts: RefCell::default(),
                    gathers: super::nested::has_reverse(&agg.subs),
                    steps: Vec::new(),
                    subs: if super::nested::is_nested(&agg.kind) {
                        Vec::new()
                    } else {
                        Self::open(&agg.subs, &plan.subs, reader, segment, lasting)?
                    },
                })
            })
            .collect()
    }

    /// Fills `values` with the values of `doc`, or the `missing` value when it has none.
    pub fn read_values(&mut self, plan: &Plan, doc: DocId) {
        plan.values(&self.columns, doc, &mut self.values);
    }

    /// Fills `slots` with the distinct slots of `doc`, in order. False when this reader has no slots, `doc` has no
    /// values, or a value falls outside the segment's slots: then the values must be read instead.
    pub fn read_slots(&mut self, doc: DocId) -> bool {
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
        !self.slots.is_empty()
    }

    /// Fills `slots` with the slot of each of `docs`, in order, reading the column a block at a time. False when
    /// this reader has no slots, the column may hold several values per document, or a document has no value or
    /// one outside the segment's slots: then each document must be read alone.
    pub fn block_slots(&mut self, docs: &[DocId]) -> bool {
        self.slots.clear();
        match self.slotting {
            Slotting::None => false,
            Slotting::Ordinals { .. } => {
                let Some(column) = self
                    .columns
                    .only_text()
                    .map(|text| text.ords())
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
        let mut text = String::new();
        if let (Some(column), Ok(ord)) = (self.columns.only_text(), u64::try_from(ord)) {
            let _ = column.ord_to_str(ord, &mut text);
        }
        text.into()
    }

    /// The bucket key of a slot's value or ordinal `raw`.
    #[must_use]
    pub fn key(&self, agg: &Agg, raw: i64) -> Key {
        if let Slotting::Ordinals { count } = self.slotting {
            let Ok(ord) = usize::try_from(raw) else {
                return Key::Text(Arc::default());
            };
            let mut texts = self.texts.borrow_mut();
            if texts.is_empty() {
                texts.resize(count, None);
            }
            let text = texts[ord].get_or_insert_with(|| self.text(raw));
            return Key::Text(Arc::clone(text));
        }
        bucket_key(agg, &Val::Int(raw)).unwrap_or(Key::Long(raw))
    }
}

/// Whether a column holds at most one value per document.
fn single<T: PartialOrd + Copy + std::fmt::Debug + Send + Sync + 'static>(
    column: &Column<T>,
) -> bool {
    column.get_cardinality() != Cardinality::Multivalued
}

/// The slots of `agg` over `columns`: only for a keyword column alone, or a whole-number column alone with a rule
/// that keeps the slots few.
fn slotting(agg: &Agg, typed: &Typed, columns: &Columns) -> Slotting {
    let rule = match (&agg.kind, typed) {
        (AggKind::Terms { .. }, Typed::Keyword | Typed::Ip) => {
            return match columns.only_text().map(|column| column.num_terms()) {
                Some(count) if count <= MAX_SLOTS => Slotting::Ordinals { count },
                _ => Slotting::None,
            };
        }
        (AggKind::Terms { .. }, Typed::Integer | Typed::Date(_)) => Rule::Identity,
        (
            AggKind::Histogram {
                interval, offset, ..
            },
            Typed::Integer | Typed::Date(_),
        ) => Rule::Histogram {
            interval: *interval,
            offset: *offset,
        },
        (
            AggKind::DateHistogram {
                interval: Some(interval),
                zone: super::zone::Zone::UTC,
                ..
            },
            Typed::Integer | Typed::Date(_),
        ) => match width(*interval) {
            Some((phase, width)) => Rule::Width { phase, width },
            None => return Slotting::None,
        },
        _ => return Slotting::None,
    };
    let Some(column) = columns.only_i64() else {
        return Slotting::None;
    };
    let (low, high) = (
        rule.index(column.min_value()),
        rule.index(column.max_value()),
    );
    high.checked_sub(low)
        .and_then(|span| usize::try_from(span).ok())
        .map(|span| span + 1)
        .filter(|count| *count <= MAX_SLOTS)
        .map_or(Slotting::None, |count| Slotting::Numbers {
            rule,
            base: low,
            count,
        })
}

/// The phase and width of an interval whose buckets all have the same length in UTC.
fn width(interval: Interval) -> Option<(i64, i64)> {
    match interval {
        Interval::Fixed(span) if span > 0 => Some((0, span)),
        Interval::Calendar(Calendar::Minute) => Some((0, MINUTE)),
        Interval::Calendar(Calendar::Hour) => Some((0, HOUR)),
        Interval::Calendar(Calendar::Day) => Some((0, DAY)),
        // Weeks start on Monday, and 1970-01-01 was a Thursday.
        Interval::Calendar(Calendar::Week) => Some((-3 * DAY, 7 * DAY)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
