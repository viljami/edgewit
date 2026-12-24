//! The places of a part, some left out, longer than they are, or next to where they are.

use tantivy::DocId;

use super::{super::source::Side, Boxed, NO_MORE, Places};

/// Those with few enough positions between their words.
pub struct MaxGaps {
    part: Boxed,
    most: i32,
}

impl MaxGaps {
    pub fn new(part: Boxed, most: i32) -> Self {
        Self { part, most }
    }
}

impl Places for MaxGaps {
    fn seek(&mut self, target: DocId) -> DocId {
        self.part.seek(target)
    }

    fn enter(&mut self, doc: DocId) {
        self.part.enter(doc);
    }

    fn next(&mut self) -> i32 {
        loop {
            let start = self.part.next();
            if start == NO_MORE || self.part.gaps() <= self.most {
                return start;
            }
        }
    }

    fn start(&self) -> i32 {
        self.part.start()
    }

    fn end(&self) -> i32 {
        self.part.end()
    }

    fn gaps(&self) -> i32 {
        self.part.gaps()
    }

    fn size_hint(&self) -> u32 {
        self.part.size_hint()
    }
}

/// With more positions before and after them.
pub struct Extended {
    part: Boxed,
    before: i32,
    after: i32,
    /// Whether it is past the start of the document.
    is_started: bool,
}

impl Extended {
    pub fn new(part: Boxed, before: i32, after: i32) -> Self {
        Self {
            part,
            before,
            after,
            is_started: false,
        }
    }
}

impl Places for Extended {
    fn seek(&mut self, target: DocId) -> DocId {
        self.part.seek(target)
    }

    fn enter(&mut self, doc: DocId) {
        self.part.enter(doc);
        self.is_started = false;
    }

    fn next(&mut self) -> i32 {
        self.is_started = true;
        self.part.next();
        self.start()
    }

    fn start(&self) -> i32 {
        match self.part.start() {
            _ if !self.is_started => -1,
            NO_MORE => NO_MORE,
            start => start.saturating_sub(self.before).max(0),
        }
    }

    fn end(&self) -> i32 {
        match self.part.end() {
            _ if !self.is_started => -1,
            NO_MORE => NO_MORE,
            end => end.saturating_add(self.after).min(NO_MORE - 1),
        }
    }

    fn gaps(&self) -> i32 {
        self.part.gaps()
    }

    fn size_hint(&self) -> u32 {
        self.part.size_hint()
    }
}

/// The position right before each, or right after it.
pub struct Beside {
    part: Boxed,
    side: Side,
}

impl Beside {
    pub fn new(part: Boxed, side: Side) -> Self {
        Self { part, side }
    }
}

impl Places for Beside {
    fn seek(&mut self, target: DocId) -> DocId {
        self.part.seek(target)
    }

    fn enter(&mut self, doc: DocId) {
        self.part.enter(doc);
    }

    fn next(&mut self) -> i32 {
        self.part.next();
        self.start()
    }

    fn start(&self) -> i32 {
        match (self.side, self.part.start(), self.part.end()) {
            (_, -1, _) => -1,
            (_, NO_MORE, _) => NO_MORE,
            (Side::Before, start, _) => (start - 1).max(0),
            (Side::After, _, end) => end.saturating_add(1).min(NO_MORE - 1),
        }
    }

    fn end(&self) -> i32 {
        self.start()
    }

    fn gaps(&self) -> i32 {
        0
    }

    fn size_hint(&self) -> u32 {
        self.part.size_hint()
    }
}
