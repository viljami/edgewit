//! The places of one word.

use tantivy::{
    DocId, DocSet, SegmentReader, Term,
    postings::{Postings, SegmentPostings},
    schema::{Field, IndexRecordOption},
};

use super::{NO_MORE, Places};

pub struct Word {
    postings: SegmentPostings,
    positions: Vec<u32>,
    next: usize,
    at: i32,
}

impl Word {
    /// `word` of the field at `path`; `None` when the segment does not have it.
    pub fn open(
        reader: &SegmentReader,
        text: Field,
        path: &str,
        word: &str,
    ) -> tantivy::Result<Option<Self>> {
        let mut term = Term::from_field_json_path(text, path, true);
        term.append_type_and_str(word);
        let index = reader.inverted_index(text)?;
        let postings = index.read_postings(&term, IndexRecordOption::WithFreqsAndPositions)?;
        Ok(postings.map(|postings| Self {
            postings,
            positions: Vec::new(),
            next: 0,
            at: -1,
        }))
    }
}

impl Places for Word {
    fn seek(&mut self, target: DocId) -> DocId {
        if self.postings.doc() < target {
            self.postings.seek(target);
        }
        self.postings.doc()
    }

    fn enter(&mut self, _: DocId) {
        self.next = 0;
        self.at = -1;
        self.postings.positions(&mut self.positions);
    }

    fn next(&mut self) -> i32 {
        let position = self.positions.get(self.next);
        self.next += 1;
        self.at = position.map_or(NO_MORE, |&at| i32::try_from(at).unwrap_or(NO_MORE));
        self.at
    }

    fn start(&self) -> i32 {
        self.at
    }

    fn end(&self) -> i32 {
        self.at
    }

    fn gaps(&self) -> i32 {
        0
    }

    fn size_hint(&self) -> u32 {
        self.postings.size_hint()
    }
}
