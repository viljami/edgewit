//! The slots of a `terms` with nothing inside, a block of documents at a time ([`crate::aggs::leaves`]).

use tantivy::DocId;

use super::{Reader, Rule, Slotting, single};
use crate::{
    aggs::{leaves::NONE, request::Agg, values::Key},
    search::column::Keywords,
};

impl Reader {
    /// Whether every value of the segment that gets a bucket has a slot, and its document one of each at most.
    #[must_use]
    pub fn has_leaf_slots(&self) -> bool {
        !self.picks
            && match self.slotting {
                Slotting::None => false,
                Slotting::Ordinals { .. } => true,
                Slotting::Numbers { rule, .. } => {
                    matches!(rule, Rule::Identity) && self.columns.only_i64().is_some_and(single)
                }
            }
    }

    /// The same, and whether a document has one value at most.
    #[must_use]
    pub fn has_one_leaf_slot(&self) -> bool {
        self.has_leaf_slots()
            && self
                .columns
                .only_text()
                .is_none_or(|column| single(column.ords()))
    }

    /// Fills `leaves` with the slots of `docs`.
    pub fn read_leaf_slots(&mut self, docs: &[DocId], leaves: &mut Vec<u32>) {
        if self.read_leaf_slot_of_each(docs, leaves) {
            leaves.retain(|slot| *slot != NONE);
            return;
        }
        leaves.clear();
        let Some(column) = self.columns.only_text() else {
            return;
        };
        for doc in docs {
            let start = leaves.len();
            let ords = column.ords().values_for_doc(*doc);
            for slot in ords.filter_map(|ord| u32::try_from(ord).ok()) {
                // A document counts once for a value that it has twice.
                if !leaves[start..].contains(&slot) {
                    leaves.push(slot);
                }
            }
        }
    }

    /// Fills `leaves` with a slot for each of `docs`, [`NONE`] for one without a value. False when a document may have
    /// several.
    pub fn read_leaf_slot_of_each(&mut self, docs: &[DocId], leaves: &mut Vec<u32>) -> bool {
        leaves.clear();
        match self.slotting {
            Slotting::None => false,
            Slotting::Numbers { base, .. } => {
                let Some(column) = self.columns.only_i64() else {
                    return false;
                };
                self.firsts.clear();
                self.firsts.resize(docs.len(), None);
                column.first_vals(docs, &mut self.firsts);
                let slot = |value: i64| u32::try_from(value.checked_sub(base)?).ok();
                let slots = self.firsts.iter().map(|value| value.and_then(slot));
                leaves.extend(slots.map(|slot| slot.unwrap_or(NONE)));
                true
            }
            Slotting::Ordinals { .. } => {
                let ords = self.columns.only_text().map(Keywords::ords);
                let Some(ords) = ords.filter(|ords| single(ords)) else {
                    return false;
                };
                self.ords.clear();
                self.ords.resize(docs.len(), None);
                ords.first_vals(docs, &mut self.ords);
                let slots = self
                    .ords
                    .iter()
                    .map(|ord| ord.and_then(|ord| u32::try_from(ord).ok()));
                leaves.extend(slots.map(|slot| slot.unwrap_or(NONE)));
                true
            }
        }
    }

    /// The key of the bucket of `slot`.
    #[must_use]
    pub fn leaf_key(&self, agg: &Agg, slot: u32) -> Key {
        let base = match self.slotting {
            Slotting::Numbers { base, .. } => base,
            Slotting::None | Slotting::Ordinals { .. } => 0,
        };
        self.key(agg, base + i64::from(slot))
    }
}
