//! Hits sorted by a whole-number field (`long`, `date`, `integer`, ...), read from the best blocks of documents
//! first, as Lucene's numeric sort optimization skips by points: every 1024 documents of a segment get the lowest and
//! highest value they hold (and whether one lacks the field, see [`spans`]), so the blocks go by best bound first,
//! and once a block's bound sorts after the last hit kept, no later block holds a better one.
//!
//! The total is counted separately, up to `track_total_hits`, as the plain path counts it.

use std::{cmp::Ordering, sync::Arc};

use tantivy::{
    DocId, DocSet, SegmentOrdinal, SegmentReader, TERMINATED,
    collector::Collector,
    columnar::Column,
    query::{Scorer, Weight},
};

use super::{Collected, Hit, SegmentHits, TopHits, best, compare_keys};
use crate::search::{
    column::spans::{BLOCK, spans},
    sort::{Key, SortKind},
};
use crate::stop::{self, Pace};

impl TopHits {
    /// The segment's hits and count read best block first, when the first sort field is a whole-number column and
    /// no score is needed; `None` otherwise.
    pub(super) fn by_blocks(
        &self,
        weight: &dyn Weight,
        ordinal: SegmentOrdinal,
        reader: &SegmentReader,
    ) -> tantivy::Result<Option<Collected>> {
        let Some(field) = self.fields.first() else {
            return Ok(None);
        };
        if self.scoring
            || self.in_doc_order()
            || self.keep == 0
            || self.after.is_some()
            || self.groups.is_some()
            || !matches!(field.kind, SortKind::Long | SortKind::Int)
            || !field.by_best()
            // The spans are of the numbers as they are stored.
            || field.dates.as_ref().is_some_and(|dates| dates.stored != dates.wanted)
        {
            return Ok(None);
        }
        let mut child = self.for_segment(ordinal, reader)?;
        let Some(column) = child
            .keys
            .first_columns()
            .and_then(|columns| columns.only_i64())
            .cloned()
        else {
            return Ok(None);
        };
        let spans = spans(reader, &field.spec.field, &column);
        let total = self.count_matches(weight, reader)?;
        if total == 0 {
            return Ok(Some(Collected::default()));
        }
        // Each block's best key: its best value, or the missing key when that sorts first.
        let bounds: Vec<Key> = spans
            .iter()
            .map(|span| {
                let value = span
                    .values
                    .map(|(low, high)| Key::Long(if field.spec.descending { high } else { low }));
                let missing = span.missing.then(|| field.missing.clone());
                match (value, missing) {
                    (Some(value), Some(missing)) => {
                        if field.compare(&missing, &value) == Ordering::Less {
                            missing
                        } else {
                            value
                        }
                    }
                    (value, missing) => value.or(missing).unwrap_or_else(|| field.missing.clone()),
                }
            })
            .collect();
        let mut order: Vec<usize> = (0..bounds.len()).collect();
        order.sort_by(|&a, &b| field.compare(&bounds[a], &bounds[b]).then(a.cmp(&b)));
        let mut reading = Reading {
            child: &mut child,
            scorer: weight.scorer(reader, 1.0)?,
            column,
            descending: field.spec.descending,
            weight,
            reader,
            worst: None,
            read_to: 0,
        };
        for index in order {
            if stop::now() {
                break;
            }
            let start = DocId::try_from(index)
                .unwrap_or(DocId::MAX)
                .saturating_mul(BLOCK);
            if let Some((keys, global)) = &reading.worst {
                match field.compare(&bounds[index], &keys[0]) {
                    Ordering::Greater => break,
                    // A tie goes to the earlier document: a block after the last hit kept cannot win it.
                    Ordering::Equal
                        if self.fields.len() == 1
                            && reading.child.base + u64::from(start) > *global =>
                    {
                        break;
                    }
                    _ => {}
                }
            }
            reading.block(start, start.saturating_add(BLOCK))?;
        }
        best(&self.fields, &mut child.collected.hits, self.keep);
        child.collected.total = total;
        child.collected.max_score = Some(0.0);
        Ok(Some(child.collected))
    }

    /// The segment's live matches, counted up to one past what the shard still has to count.
    fn count_matches(&self, weight: &dyn Weight, reader: &SegmentReader) -> tantivy::Result<u64> {
        let alive = reader.alive_bitset();
        let mut scorer = weight.scorer(reader, 1.0)?;
        let (mut total, count) = (0, self.remaining());
        let mut doc = scorer.doc();
        let mut pace = Pace::default();
        while doc != TERMINATED && total <= count && !pace.late() {
            if alive.is_none_or(|alive| alive.is_alive(doc)) {
                total += 1;
            }
            doc = scorer.advance();
        }
        Ok(total)
    }
}

/// Reads blocks of one segment into its hits.
struct Reading<'a> {
    child: &'a mut SegmentHits,
    scorer: Box<dyn Scorer>,
    /// The first sort field's values.
    column: Column<i64>,
    descending: bool,
    weight: &'a dyn Weight,
    reader: &'a SegmentReader,
    /// The keys and global doc id of the last hit kept, once `keep` hits are kept.
    worst: Option<(Vec<Key>, u64)>,
    /// Where the scorer's last block ended: it has passed every match before.
    read_to: DocId,
}

impl Reading<'_> {
    /// Keeps the matches in `start..end` that sort before the last hit kept.
    fn block(&mut self, start: DocId, end: DocId) -> tantivy::Result<()> {
        if start < self.read_to {
            // A block before what the scorer has read: it only goes forward.
            self.scorer = self.weight.scorer(self.reader, 1.0)?;
        }
        self.read_to = end;
        let alive = self.reader.alive_bitset();
        let child = &mut *self.child;
        let fields = Arc::clone(&child.fields);
        // The last hit's value, to drop a document whose value sorts after it without building its keys.
        let worst = match self.worst.as_ref().map(|(keys, _)| &keys[0]) {
            Some(Key::Long(value)) => Some(*value),
            _ => None,
        };
        // A scorer already past `start` is on its first match at or after it; seeking back is not allowed.
        let mut doc = if self.scorer.doc() >= start {
            self.scorer.doc()
        } else {
            self.scorer.seek(start)
        };
        while doc < end && !stop::late() {
            if alive.is_none_or(|alive| alive.is_alive(doc))
                && !sorts_after(&self.column, self.descending, doc, worst)
            {
                let global = child.base + u64::from(doc);
                let keep = self.worst.as_ref().is_none_or(|(worst, worst_global)| {
                    let first = child
                        .keys
                        .first_key(&fields, doc, global, 0.0, &child.index);
                    if first.is_some_and(|first| {
                        fields[0].compare(&first, &worst[0]) == Ordering::Greater
                    }) {
                        return false;
                    }
                    let keys = child.keys.keys(&fields, doc, global, 0.0, &child.index);
                    compare_keys(&fields, &keys, worst).then(global.cmp(worst_global))
                        == Ordering::Less
                });
                if keep {
                    child.collected.hits.push(Hit {
                        keys: child.keys.keys(&fields, doc, global, 0.0, &child.index),
                        score: 0.0,
                        address: tantivy::DocAddress::new(child.ordinal, doc),
                        global,
                        target: child.target,
                        rescored: 0,
                        group: None,
                    });
                    if child.collected.hits.len() >= child.keep.saturating_mul(2).max(64) {
                        self.worst = prune(child);
                    }
                }
            }
            doc = self.scorer.advance();
        }
        // Between blocks, as soon as there are enough hits: the next block may be skipped whole.
        if child.collected.hits.len() >= child.keep {
            self.worst = prune(child);
        }
        Ok(())
    }
}

/// Whether `doc`'s value in `column` sorts strictly after `worst`; false when either is unknown (a document without a
/// value sorts by the missing key, which only the keys compare).
fn sorts_after(column: &Column<i64>, descending: bool, doc: DocId, worst: Option<i64>) -> bool {
    let Some(worst) = worst else {
        return false;
    };
    let values = column.values_for_doc(doc);
    if descending {
        values.max().is_some_and(|value| value < worst)
    } else {
        values.min().is_some_and(|value| value > worst)
    }
}

/// Keeps `child`'s best `keep` hits; the keys and global doc id of the last.
fn prune(child: &mut SegmentHits) -> Option<(Vec<Key>, u64)> {
    best(&child.fields, &mut child.collected.hits, child.keep);
    child
        .collected
        .hits
        .last()
        .map(|hit| (hit.keys.clone(), hit.global))
}
