//! The places of a phrase in one segment: the documents and positions of the term, or of any of the terms, that each
//! may hold, and how often a phrase occurs in a document.

use tantivy::{
    DocId, DocSet, Term,
    postings::{Postings, SegmentPostings},
};

use super::{Clause, u32_f32};
use crate::search::sloppy;

/// The postings of one place: of a term, and of the others that it may hold instead.
pub struct Place {
    term: SegmentPostings,
    others: Vec<SegmentPostings>,
}

impl Place {
    /// `None` without postings: no term of the place is in the segment.
    pub fn new(postings: impl IntoIterator<Item = SegmentPostings>) -> Option<Self> {
        let mut postings = postings.into_iter();
        Some(Self {
            term: postings.next()?,
            others: postings.collect(),
        })
    }

    /// The postings that are on the current document.
    fn here(&mut self) -> impl Iterator<Item = &mut SegmentPostings> {
        let doc = self.doc();
        std::iter::once(&mut self.term)
            .chain(&mut self.others)
            .filter(move |postings| postings.doc() == doc)
    }
}

impl DocSet for Place {
    fn advance(&mut self) -> DocId {
        if self.others.is_empty() {
            return self.term.advance();
        }
        self.here().for_each(|postings| {
            postings.advance();
        });
        self.doc()
    }

    fn seek(&mut self, target: DocId) -> DocId {
        if self.others.is_empty() {
            return self.term.seek(target);
        }
        let all = std::iter::once(&mut self.term).chain(&mut self.others);
        for postings in all.filter(|postings| postings.doc() < target) {
            postings.seek(target);
        }
        self.doc()
    }

    fn doc(&self) -> DocId {
        let others = self.others.iter().map(DocSet::doc);
        others.fold(self.term.doc(), DocId::min)
    }

    fn size_hint(&self) -> u32 {
        let others = self.others.iter().map(DocSet::size_hint);
        others.fold(self.term.size_hint(), u32::saturating_add)
    }
}

impl Postings for Place {
    fn term_freq(&self) -> u32 {
        let doc = self.doc();
        std::iter::once(&self.term)
            .chain(&self.others)
            .filter(|postings| postings.doc() == doc)
            .map(Postings::term_freq)
            .fold(0, u32::saturating_add)
    }

    fn append_positions_with_offset(&mut self, offset: u32, output: &mut Vec<u32>) {
        let start = output.len();
        self.here()
            .for_each(|postings| postings.append_positions_with_offset(offset, output));
        if !self.others.is_empty() {
            output[start..].sort_unstable();
        }
    }
}

/// For each place of `clause`, a number that places share when a term may be in both.
pub fn shared(clause: &Clause) -> Vec<usize> {
    let terms: Vec<&Term> = clause.terms.iter().map(|(term, _)| term).collect();
    let mut ids: Vec<usize> = terms
        .iter()
        .map(|term| terms.iter().position(|other| other == term).unwrap_or(0))
        .collect();
    let last = ids.len().saturating_sub(1);
    for place in 0..last {
        if clause.others.contains(terms[place]) {
            let (from, to) = (ids[place], ids[last]);
            ids.iter_mut()
                .filter(|id| **id == from)
                .for_each(|id| *id = to);
        }
    }
    ids
}

/// Reads the positions of each place in the current document into `buffers`, reusing their memory.
fn read_positions(places: &mut [Place], buffers: &mut Vec<Vec<u32>>) {
    buffers.resize_with(places.len(), Vec::new);
    for (place, buffer) in places.iter_mut().zip(buffers) {
        place.positions(buffer);
    }
}

/// How often the terms appear within the slop of their places in the current document; `shared` is [`shared`]'s.
pub fn sloppy_freq(
    places: &mut [Place],
    clause: &Clause,
    shared: &[usize],
    buffers: &mut Vec<Vec<u32>>,
) -> f32 {
    read_positions(places, buffers);
    let terms: Vec<(&[u32], u32, usize)> = buffers
        .iter()
        .zip(&clause.terms)
        .zip(shared)
        .map(|((found, (_, offset)), id)| (found.as_slice(), *offset, *id))
        .collect();
    sloppy::freq(&terms, clause.slop, !clause.others.is_empty())
}

/// How often the terms appear at their relative positions in the current document.
pub fn phrase_freq(
    places: &mut [Place],
    terms: &[(Term, u32)],
    buffers: &mut Vec<Vec<u32>>,
) -> f32 {
    read_positions(places, buffers);
    let Some((starts, others)) = buffers.split_first() else {
        return 0.0;
    };
    let offset0 = terms[0].1;
    let count = starts
        .iter()
        .filter_map(|&position| position.checked_sub(offset0))
        .filter(|&start| {
            others
                .iter()
                .zip(&terms[1..])
                .all(|(positions, (_, offset))| positions.binary_search(&(start + offset)).is_ok())
        })
        .count();
    u32::try_from(count).map_or(f32::MAX, u32_f32)
}
