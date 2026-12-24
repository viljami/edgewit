//! The places of one of several parts, without those that have another one in them.

use std::{cmp::Reverse, collections::BinaryHeap};

use tantivy::{DocId, TERMINATED};

use super::{Boxed, NO_MORE, Places};

/// The part whose place is the present one.
#[derive(Clone, Copy)]
enum Current {
    /// Before the first place.
    Unset,
    Part(usize),
    Over,
}

pub struct Any {
    parts: Vec<Boxed>,
    /// The document that each part is at.
    docs: Vec<DocId>,
    /// The end and the start of each part, and its number: the one that ends first, and of those the shortest, on top.
    queue: BinaryHeap<(Reverse<i32>, i32, Reverse<usize>)>,
    current: Current,
}

impl Any {
    pub fn new(parts: Vec<Boxed>) -> Self {
        Self {
            docs: vec![0; parts.len()],
            queue: BinaryHeap::with_capacity(parts.len()),
            parts,
            current: Current::Unset,
        }
    }

    fn put(&mut self, at: usize) {
        let part = &self.parts[at];
        self.queue
            .push((Reverse(part.end()), part.start(), Reverse(at)));
    }

    /// Makes the first of the queue the present place.
    fn take(&mut self) -> i32 {
        if let Some(top) = self.queue.peek() {
            self.current = Current::Part(top.2.0);
        }
        self.start()
    }
}

impl Places for Any {
    fn seek(&mut self, target: DocId) -> DocId {
        let mut first = TERMINATED;
        for (doc, part) in self.docs.iter_mut().zip(&mut self.parts) {
            *doc = part.seek(target);
            first = first.min(*doc);
        }
        first
    }

    fn enter(&mut self, doc: DocId) {
        self.queue.clear();
        self.current = Current::Unset;
        for at in 0..self.parts.len() {
            if self.docs[at] == doc {
                self.parts[at].enter(doc);
                self.parts[at].next();
                self.put(at);
            }
        }
    }

    fn next(&mut self) -> i32 {
        let Current::Part(_) = self.current else {
            return self.take();
        };
        let (start, end) = (self.start(), self.end());
        while let Some(&(Reverse(last), first, Reverse(at))) = self.queue.peek() {
            let holds = |position: i32| (first..=last).contains(&position);
            if !(holds(start) && holds(end)) {
                break;
            }
            self.queue.pop();
            if self.parts[at].next() != NO_MORE {
                self.put(at);
            }
        }
        if self.queue.is_empty() {
            self.current = Current::Over;
            return NO_MORE;
        }
        self.take()
    }

    fn start(&self) -> i32 {
        match self.current {
            Current::Unset => -1,
            Current::Part(at) => self.parts[at].start(),
            Current::Over => NO_MORE,
        }
    }

    fn end(&self) -> i32 {
        match self.current {
            Current::Unset => -1,
            Current::Part(at) => self.parts[at].end(),
            Current::Over => NO_MORE,
        }
    }

    fn gaps(&self) -> i32 {
        match self.current {
            Current::Part(at) => self.parts[at].gaps(),
            Current::Unset | Current::Over => 0,
        }
    }

    fn size_hint(&self) -> u32 {
        let hints = self.parts.iter().map(|part| part.size_hint());
        hints.fold(0, u32::saturating_add)
    }
}
