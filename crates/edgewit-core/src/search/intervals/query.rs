//! The documents that a [`Source`] is in, scored by how often it is there and how close together, as Lucene's
//! `IntervalQuery` scores them.

use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED,
    query::{EmptyScorer, EnableScoring, Explanation, Query, Scorer, Weight},
    schema::Field,
};

use super::{
    places::{self, Boxed, NO_MORE},
    source::Source,
};
use crate::stop::Pace;

#[derive(Debug, Clone)]
pub struct IntervalsQuery {
    /// The field of the index with the words of every `text` field.
    pub text: Field,
    /// The path of the field that the query names.
    pub field: String,
    pub source: Source,
    pub boost: f32,
}

impl Query for IntervalsQuery {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl IntervalsQuery {
    fn open(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Option<Found>> {
        let places = places::open(&self.source, reader, self.text, &self.field)?;
        Ok(places.map(|places| {
            let mut found = Found {
                places,
                min_extent: self.source.min_extent(),
                weight: boost * self.boost,
                doc: 0,
                freq: None,
            };
            found.settle(0);
            found
        }))
    }
}

impl Weight for IntervalsQuery {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(match self.open(reader, boost)? {
            Some(found) => Box::new(found),
            None => Box::new(EmptyScorer),
        })
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let found = self.open(reader, 1.0)?;
        let Some(mut found) = found.filter(|found| found.doc <= doc) else {
            return Err(unmatched(doc));
        };
        if found.seek(doc) != doc {
            return Err(unmatched(doc));
        }
        let mut shown = Explanation::new(
            "Saturation function on interval frequency, computed as w * S / (S + k) from:",
            found.score(),
        );
        shown.add_const("w, weight of this function", found.weight);
        shown.add_const(
            "k, pivot feature value that would give a score contribution equal to w/2",
            PIVOT,
        );
        shown.add_detail(Explanation::new_with_string(
            format!(
                "S, the sloppy frequency of the interval query {}:{}",
                self.field, self.source
            ),
            found.freq(),
        ));
        Ok(shown)
    }
}

fn unmatched(doc: DocId) -> tantivy::TantivyError {
    tantivy::TantivyError::InvalidArgument(format!("Document #({doc}) does not match"))
}

/// The frequency that gives half the highest score.
const PIVOT: f32 = 1.0;

struct Found {
    places: Boxed,
    min_extent: i32,
    weight: f32,
    doc: DocId,
    /// How often the source is in the document, a place counting less the wider it is.
    freq: Option<f32>,
}

impl Found {
    /// Goes to the first document at or after `target` with a place.
    fn settle(&mut self, mut target: DocId) -> DocId {
        let mut pace = Pace::default();
        self.freq = None;
        loop {
            self.doc = self.places.seek(target);
            if self.doc == TERMINATED {
                return TERMINATED;
            }
            self.places.enter(self.doc);
            if self.places.next() != NO_MORE {
                return self.doc;
            }
            if pace.late() {
                self.doc = TERMINATED;
                return TERMINATED;
            }
            target = self.doc + 1;
        }
    }

    fn freq(&mut self) -> f32 {
        if let Some(freq) = self.freq {
            return freq;
        }
        let mut freq = 0.0;
        let mut pace = Pace::default();
        loop {
            let width = places::width(self.places.start(), self.places.end());
            let more = width.wrapping_sub(self.min_extent);
            freq = add(freq, 1.0 / f64::from(more.wrapping_add(1).max(1)));
            if self.places.next() == NO_MORE || pace.late() {
                break;
            }
        }
        self.freq = Some(freq);
        freq
    }
}

/// `sum` with `more`, rounded at each step as Java does.
fn add(sum: f32, more: f64) -> f32 {
    crate::search::bm25::f32_of(f64::from(sum) + more)
}

impl DocSet for Found {
    fn advance(&mut self) -> DocId {
        if self.doc == TERMINATED {
            return TERMINATED;
        }
        self.settle(self.doc + 1)
    }

    fn seek(&mut self, target: DocId) -> DocId {
        if self.doc >= target {
            return self.doc;
        }
        self.settle(target)
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn size_hint(&self) -> u32 {
        self.places.size_hint()
    }
}

impl Scorer for Found {
    fn score(&mut self) -> Score {
        self.weight * (1.0 - PIVOT / (PIVOT + self.freq()))
    }
}
