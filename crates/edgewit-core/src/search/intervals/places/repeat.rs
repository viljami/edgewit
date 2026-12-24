//! The same thing several times, each at another place.

use tantivy::DocId;

use super::{Boxed, NO_MORE, Places, width};

pub struct Repeat {
    part: Boxed,
    /// The last places of the part, the first of them at `first`.
    ring: Vec<(i32, i32)>,
    first: usize,
    is_started: bool,
    is_over: bool,
}

impl Repeat {
    pub fn new(part: Boxed, times: usize) -> Self {
        Self {
            part,
            ring: vec![(-1, -1); times],
            first: 0,
            is_started: false,
            is_over: false,
        }
    }

    /// Puts the next place of the part at `at`.
    fn read(&mut self, at: usize) -> i32 {
        if self.part.next() == NO_MORE {
            self.is_over = true;
            return NO_MORE;
        }
        self.ring[at] = (self.part.start(), self.part.end());
        self.start()
    }
}

impl Places for Repeat {
    fn seek(&mut self, target: DocId) -> DocId {
        self.part.seek(target)
    }

    fn enter(&mut self, doc: DocId) {
        self.part.enter(doc);
        self.ring.fill((-1, -1));
        self.is_started = false;
        self.is_over = false;
    }

    fn next(&mut self) -> i32 {
        if self.is_over {
            return NO_MORE;
        }
        if self.is_started {
            let oldest = self.first;
            self.first = (self.first + 1) % self.ring.len();
            return self.read(oldest);
        }
        self.first = 0;
        for at in 0..self.ring.len() {
            if self.read(at) == NO_MORE {
                return NO_MORE;
            }
        }
        self.is_started = true;
        self.start()
    }

    fn start(&self) -> i32 {
        if self.is_over {
            return NO_MORE;
        }
        self.ring[self.first].0
    }

    fn end(&self) -> i32 {
        if self.is_over {
            return NO_MORE;
        }
        self.ring[(self.first + self.ring.len() - 1) % self.ring.len()].1
    }

    /// As Lucene has it: right for words, and less than that for longer parts.
    fn width(&self) -> i32 {
        let widths = self.ring.iter().map(|&(start, end)| width(end, start));
        widths.fold(0, i32::wrapping_add)
    }

    fn gaps(&self) -> i32 {
        width(self.start(), self.end()).wrapping_sub(self.width())
    }

    fn size_hint(&self) -> u32 {
        self.part.size_hint()
    }
}
