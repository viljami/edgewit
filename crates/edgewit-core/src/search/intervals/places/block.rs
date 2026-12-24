//! Parts that are one right after the other.

use tantivy::DocId;

use super::{Boxed, NO_MORE, Places, enter_all, fewest, seek_all};

pub struct Block {
    parts: Vec<Boxed>,
    start: i32,
    end: i32,
}

impl Block {
    pub fn new(parts: Vec<Boxed>) -> Self {
        Self {
            parts,
            start: -1,
            end: -1,
        }
    }

    fn finish(&mut self) -> i32 {
        self.start = NO_MORE;
        self.end = NO_MORE;
        NO_MORE
    }
}

impl Places for Block {
    fn seek(&mut self, target: DocId) -> DocId {
        seek_all(&mut self.parts, target)
    }

    fn enter(&mut self, doc: DocId) {
        enter_all(&mut self.parts, doc);
        self.start = -1;
        self.end = -1;
    }

    fn next(&mut self) -> i32 {
        if self.parts[0].next() == NO_MORE {
            return self.finish();
        }
        let mut at = 1;
        while at < self.parts.len() {
            let before = self.parts[at - 1].end();
            while self.parts[at].start() <= before {
                if self.parts[at].next() == NO_MORE {
                    return self.finish();
                }
            }
            if self.parts[at].start() == before.wrapping_add(1) {
                at += 1;
            } else {
                if self.parts[0].next() == NO_MORE {
                    return self.finish();
                }
                at = 1;
            }
        }
        self.start = self.parts[0].start();
        self.end = self.parts[at - 1].end();
        self.start
    }

    fn start(&self) -> i32 {
        self.start
    }

    fn end(&self) -> i32 {
        self.end
    }

    fn gaps(&self) -> i32 {
        0
    }

    fn size_hint(&self) -> u32 {
        fewest(&self.parts)
    }
}
