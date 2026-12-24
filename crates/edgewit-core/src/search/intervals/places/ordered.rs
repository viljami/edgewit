//! Parts that follow one another, with anything between them.

use tantivy::DocId;

use super::{Boxed, NO_MORE, Places, enter_all, fewest, seek_all, width};

pub struct Ordered {
    parts: Vec<Boxed>,
    start: i32,
    end: i32,
    gaps: i32,
    /// The first part that may have to go on.
    at: usize,
}

impl Ordered {
    pub fn new(parts: Vec<Boxed>) -> Self {
        Self {
            parts,
            start: -1,
            end: -1,
            gaps: -1,
            at: 1,
        }
    }

    /// Takes each part from `at` on to its first place after the one before it; `false` when there is none that ends
    /// before `last`. With `shorter`, a part that is there already ends the search.
    fn follow(&mut self, mut at: usize, last: i32, shorter: bool) -> bool {
        let mut before = self.parts[at - 1].end();
        loop {
            self.at = at;
            if before >= last {
                return false;
            }
            let Some(part) = self.parts.get_mut(at) else {
                return true;
            };
            if shorter && part.start() > before {
                return true;
            }
            loop {
                if part.end() >= last {
                    return false;
                }
                let start = part.next();
                if start == NO_MORE {
                    return false;
                }
                if start > before {
                    break;
                }
            }
            before = part.end();
            at += 1;
        }
    }
}

impl Places for Ordered {
    fn seek(&mut self, target: DocId) -> DocId {
        seek_all(&mut self.parts, target)
    }

    fn enter(&mut self, doc: DocId) {
        enter_all(&mut self.parts, doc);
        self.parts[0].next();
        self.at = 1;
        self.start = -1;
        self.end = -1;
        self.gaps = -1;
    }

    fn next(&mut self) -> i32 {
        self.start = NO_MORE;
        self.end = NO_MORE;
        self.gaps = NO_MORE;
        let (mut at, mut last, mut shorter) = (self.at, NO_MORE, false);
        while self.follow(at, last, shorter) {
            self.start = self.parts[0].start();
            let end = &self.parts[self.parts.len() - 1];
            self.end = end.end();
            last = end.start();
            let widths = self.parts.iter().map(|part| part.width());
            self.gaps = widths.fold(width(self.start, self.end), i32::wrapping_sub);
            at = 1;
            shorter = true;
            self.at = at;
            if self.parts[0].next() == NO_MORE {
                break;
            }
        }
        self.start
    }

    fn start(&self) -> i32 {
        self.start
    }

    fn end(&self) -> i32 {
        self.end
    }

    fn gaps(&self) -> i32 {
        self.gaps
    }

    fn size_hint(&self) -> u32 {
        fewest(&self.parts)
    }
}
