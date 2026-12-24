//! Parts in any order, also one within the other.

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, binary_heap::PeekMut},
};

use tantivy::DocId;

use super::{Boxed, NO_MORE, Places, enter_all, fewest, seek_all, width};

pub struct Unordered {
    parts: Vec<Boxed>,
    /// The start and the end of each part, and its number: the first one, and of those the longest, on top.
    queue: BinaryHeap<(Reverse<i32>, i32, usize)>,
    /// Where the last of the parts ends.
    furthest: i32,
    start: i32,
    end: i32,
    gaps: i32,
}

impl Unordered {
    pub fn new(parts: Vec<Boxed>) -> Self {
        Self {
            queue: BinaryHeap::with_capacity(parts.len()),
            parts,
            furthest: -1,
            start: -1,
            end: -1,
            gaps: 0,
        }
    }

    fn is_full(&self) -> bool {
        self.queue.len() == self.parts.len()
    }

    /// Takes the first part to its next place.
    fn go_on(&mut self) {
        let Some(mut top) = self.queue.peek_mut() else {
            return;
        };
        let part = &mut self.parts[top.2];
        if part.next() == NO_MORE {
            PeekMut::pop(top);
            return;
        }
        *top = (Reverse(part.start()), part.end(), top.2);
        self.furthest = self.furthest.max(part.end());
    }
}

impl Places for Unordered {
    fn seek(&mut self, target: DocId) -> DocId {
        seek_all(&mut self.parts, target)
    }

    fn enter(&mut self, doc: DocId) {
        enter_all(&mut self.parts, doc);
        self.furthest = -1;
        self.start = -1;
        self.end = -1;
        self.queue.clear();
        for (at, part) in self.parts.iter_mut().enumerate() {
            if part.next() == NO_MORE {
                break;
            }
            self.queue.push((Reverse(part.start()), part.end(), at));
            self.furthest = self.furthest.max(part.end());
        }
    }

    fn next(&mut self) -> i32 {
        while self.is_full() && self.queue.peek().is_some_and(|top| top.0.0 == self.start) {
            self.go_on();
        }
        if !self.is_full() {
            self.start = NO_MORE;
            self.end = NO_MORE;
            return NO_MORE;
        }
        while let Some(&(Reverse(start), end, _)) = self.queue.peek() {
            self.start = start;
            self.end = self.furthest;
            let widths = self.parts.iter().map(|part| part.width());
            self.gaps = widths.fold(width(self.start, self.end), i32::wrapping_sub);
            if end == self.end {
                break;
            }
            self.go_on();
            if !self.is_full() || self.end != self.furthest {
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
