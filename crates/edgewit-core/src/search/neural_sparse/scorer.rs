//! The sums of what the words of a query weigh in each document: for some documents at a time, word by word, as Lucene's
//! `BooleanScorer` does. A word that few documents have costs little, since only those are read.

use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED,
    columnar::{
        Column, ColumnIndex,
        column_index::{OptionalIndex, Set},
    },
    query::{EmptyScorer, EnableScoring, Explanation, Query, Scorer, Weight},
};

use crate::{
    features,
    search::{bm25::f32_of, column::Columns},
    store::FIELDS,
};

/// How many documents are summed up at once: 64 words of 64 bits say which of them have a sum.
const WINDOW: u32 = 4096;
const BITS: usize = 64;
/// The index has a list of the documents that have a word when fewer than one in so many do.
const FEW: u32 = 12;

/// A word of the query.
#[derive(Debug, Clone)]
pub struct Word {
    pub text: String,
    /// Where the index has its numbers.
    pub path: String,
    pub weight: f32,
}

#[derive(Debug, Clone)]
pub struct SparseQuery {
    pub words: Vec<Word>,
    pub field: String,
}

impl Query for SparseQuery {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

/// The numbers of a word in a segment.
struct Numbers {
    column: Column<i64>,
    weight: f32,
}

impl Numbers {
    fn open(reader: &SegmentReader, word: &Word, boost: f32) -> tantivy::Result<Option<Self>> {
        let columns = Columns::open_in(reader, FIELDS, &word.path)?;
        Ok(columns.only_i64().cloned().map(|column| Self {
            column,
            weight: word.weight * boost,
        }))
    }

    fn score(&self, kept: i64) -> f32 {
        self.weight * features::number(kept)
    }

    /// Calls `add` with each document from `start` until `end` that has the word, and its score.
    fn each(&self, start: DocId, end: DocId, add: &mut impl FnMut(DocId, f32)) {
        let score = |row: u32| self.score(self.column.values.get_val(row));
        match &self.column.index {
            ColumnIndex::Empty { .. } => {}
            ColumnIndex::Full => (start..end).for_each(|doc| add(doc, score(doc))),
            ColumnIndex::Optional(index) => {
                rows(index, start, end, |doc, row| add(doc, score(row)));
            }
            ColumnIndex::Multivalued(_) => {
                for doc in start..end {
                    if let Some(kept) = self.column.first(doc) {
                        add(doc, self.score(kept));
                    }
                }
            }
        }
    }
}

/// Calls `visit` with each document from `start` until `end` that is in `docs`, and how many are before it.
fn rows(docs: &OptionalIndex, start: DocId, end: DocId, mut visit: impl FnMut(DocId, u32)) {
    let (first, after) = (docs.rank(start), docs.rank(end));
    // A list of few documents finds the one at a place at once. One of many has a bit for each document.
    if (after - first).saturating_mul(FEW) < end - start {
        (first..after).for_each(|row| visit(docs.select(row), row));
        return;
    }
    let found = (start..end).filter(|doc| docs.contains(*doc));
    found
        .zip(first..after)
        .for_each(|(doc, row)| visit(doc, row));
}

impl Weight for SparseQuery {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let words = self.words.iter();
        let words = words.filter_map(|word| Numbers::open(reader, word, boost).transpose());
        let words: Vec<Numbers> = words.collect::<Result<_, _>>()?;
        if words.is_empty() {
            return Ok(Box::new(EmptyScorer));
        }
        let mut scorer = SparseScorer {
            words,
            max_doc: reader.max_doc(),
            start: 0,
            doc: 0,
            sums: vec![0.0; WINDOW as usize],
            found: [0; BITS],
        };
        scorer.fill(0);
        scorer.go_from(0);
        Ok(Box::new(scorer))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut sum = 0.0;
        let mut parts = Vec::new();
        for word in &self.words {
            let Some(numbers) = Numbers::open(reader, word, 1.0)? else {
                continue;
            };
            let Some(kept) = numbers.column.first(doc) else {
                continue;
            };
            let score = numbers.score(kept);
            sum += f64::from(score);
            let what = format!(
                "Linear function on the {} field for the {} feature, computed as w * S from:",
                self.field, word.text
            );
            let mut part = Explanation::new_with_string(what, score);
            part.add_const("w, weight of this function", word.weight);
            part.add_const("S, feature value", features::number(kept));
            parts.push(part);
        }
        let mut out = Explanation::new("sum of:", f32_of(sum));
        for part in parts {
            out.add_detail(part);
        }
        Ok(out)
    }
}

struct SparseScorer {
    words: Vec<Numbers>,
    max_doc: DocId,
    /// The first document of the window.
    start: DocId,
    doc: DocId,
    sums: Vec<f64>,
    /// A bit for each document of the window that has a sum.
    found: [u64; BITS],
}

impl SparseScorer {
    /// Sums up the documents of the window that has `doc`.
    fn fill(&mut self, doc: DocId) {
        self.start = doc - doc % WINDOW;
        let end = self.start.saturating_add(WINDOW).min(self.max_doc);
        self.sums.fill(0.0);
        self.found = [0; BITS];
        let (start, sums, found) = (self.start, &mut self.sums, &mut self.found);
        for word in &self.words {
            word.each(start, end, &mut |doc, score| {
                let at = (doc - start) as usize;
                sums[at] += f64::from(score);
                found[at / BITS] |= 1 << (at % BITS);
            });
        }
    }

    /// Goes to the first document from `target` on, which is not before the window.
    fn go_from(&mut self, target: DocId) -> DocId {
        let mut target = target;
        while target < self.max_doc {
            if target - self.start >= WINDOW {
                self.fill(target);
            }
            let at = (target - self.start) as usize;
            let mut bits = self.found[at / BITS] & (u64::MAX << (at % BITS));
            for part in at / BITS..BITS {
                if part > at / BITS {
                    bits = self.found[part];
                }
                if bits != 0 {
                    let place = u32::try_from(part * BITS).unwrap_or_default();
                    self.doc = self.start + place + bits.trailing_zeros();
                    return self.doc;
                }
            }
            target = self.start.saturating_add(WINDOW);
        }
        self.doc = TERMINATED;
        self.doc
    }
}

impl DocSet for SparseScorer {
    fn advance(&mut self) -> DocId {
        if self.doc == TERMINATED {
            return TERMINATED;
        }
        self.go_from(self.doc + 1)
    }

    fn seek(&mut self, target: DocId) -> DocId {
        if target <= self.doc {
            return self.doc;
        }
        self.go_from(target)
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn size_hint(&self) -> u32 {
        let most = self.words.iter().map(|word| word.column.values.num_vals());
        most.fold(0, u32::saturating_add).min(self.max_doc)
    }
}

impl Scorer for SparseScorer {
    fn score(&mut self) -> Score {
        f32_of(self.sums[(self.doc - self.start) as usize])
    }
}

#[cfg(test)]
mod tests;
