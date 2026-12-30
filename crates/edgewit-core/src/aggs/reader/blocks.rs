//! How documents get to the slots of their values, one at a time or a block at once.

use tantivy::{DocId, columnar::Cardinality};

use super::{Reader, Rule, Slotting, single};
use crate::{
    aggs::{include::Accept, plan::Plan, values::Key},
    search::column::{Keywords, spans::FINE},
};

impl Reader {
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
}
