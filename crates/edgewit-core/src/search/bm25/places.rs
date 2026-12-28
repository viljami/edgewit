//! The places of a phrase in one segment: the documents and positions of the term, or of any of the terms, that each
//! may hold, and how often a phrase occurs in a document.

use std::collections::HashMap;

use tantivy::{
    DocId, DocSet, Term,
    postings::{Postings, SegmentPostings},
};

use super::{Clause, u32_f32};
use crate::search::sloppy;

/// The postings of one place: of a term, and of the others that it may hold instead. Few places have others, and each
/// document that a search reads comes through here, so one without them only asks its term.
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
    #[inline]
    fn advance(&mut self) -> DocId {
        if self.others.is_empty() {
            return self.term.advance();
        }
        self.here().for_each(|postings| {
            postings.advance();
        });
        self.doc()
    }

    #[inline]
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

    #[inline]
    fn doc(&self) -> DocId {
        if self.others.is_empty() {
            return self.term.doc();
        }
        let others = self.others.iter().map(DocSet::doc);
        others.fold(self.term.doc(), DocId::min)
    }

    fn size_hint(&self) -> u32 {
        let others = self.others.iter().map(DocSet::size_hint);
        others.fold(self.term.size_hint(), u32::saturating_add)
    }
}

impl Postings for Place {
    #[inline]
    fn term_freq(&self) -> u32 {
        if self.others.is_empty() {
            return self.term.term_freq();
        }
        let doc = self.doc();
        std::iter::once(&self.term)
            .chain(&self.others)
            .filter(|postings| postings.doc() == doc)
            .map(Postings::term_freq)
            .fold(0, u32::saturating_add)
    }

    fn append_positions_with_offset(&mut self, offset: u32, output: &mut Vec<u32>) {
        if self.others.is_empty() {
            self.term.append_positions_with_offset(offset, output);
            return;
        }
        let start = output.len();
        self.here()
            .for_each(|postings| postings.append_positions_with_offset(offset, output));
        output[start..].sort_unstable();
    }
}

/// For each place of `clause`, a number that places share when a term may be in both.
pub fn shared(clause: &Clause) -> Vec<usize> {
    let mut ids: Vec<usize> = (0..clause.terms.len()).collect();
    let mut first: HashMap<&Term, usize> = HashMap::new();
    for place in 0..ids.len() {
        for term in clause.terms_at(place) {
            let (from, to) = (ids[place], ids[*first.entry(term).or_insert(place)]);
            if from != to {
                ids.iter_mut()
                    .filter(|id| **id == from)
                    .for_each(|id| *id = to);
            }
        }
    }
    ids
}

/// Reads the positions of each place in the current document into `buffers`, reusing their memory.
pub fn read_positions(places: &mut [Place], buffers: &mut Vec<Vec<u32>>) {
    buffers.resize_with(places.len(), Vec::new);
    for (place, buffer) in places.iter_mut().zip(buffers) {
        place.positions(buffer);
    }
}

/// How often the terms of `clause`, each at the positions `found`, are within the slop of their places; `shared` is
/// [`shared`]'s.
pub fn sloppy_freq<T: AsRef<[u32]>>(found: &[T], clause: &Clause, shared: &[usize]) -> f32 {
    let terms: Vec<(&[u32], u32, usize)> = found
        .iter()
        .zip(&clause.terms)
        .zip(shared)
        .map(|((found, (_, offset)), id)| (found.as_ref(), *offset, *id))
        .collect();
    sloppy::freq(&terms, clause.slop, !clause.others.is_empty())
}

/// How often `terms`, each at the positions `found`, are at their places.
pub fn phrase_freq<T: AsRef<[u32]>>(found: &[T], terms: &[(Term, u32)]) -> f32 {
    let Some((starts, others)) = found.split_first() else {
        return 0.0;
    };
    let offset0 = terms[0].1;
    let count = starts
        .as_ref()
        .iter()
        .filter_map(|&position| position.checked_sub(offset0))
        .filter(|&start| {
            others
                .iter()
                .zip(&terms[1..])
                .all(|(positions, (_, offset))| {
                    positions.as_ref().binary_search(&(start + offset)).is_ok()
                })
        })
        .count();
    u32::try_from(count).map_or(f32::MAX, u32_f32)
}
