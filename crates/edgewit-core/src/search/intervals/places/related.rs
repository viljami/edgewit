//! The places of one part by how they lie to those of another.

use tantivy::DocId;

use super::{super::source::Relation, Boxed, NO_MORE, Places};

/// Those with a place of the other part in them, around them, or that share a position with one.
pub struct Related {
    relation: Relation,
    /// The part whose places these are, and the other one.
    parts: [Boxed; 2],
    /// Whether the other part has no more places.
    is_over: bool,
}

impl Related {
    pub fn new(relation: Relation, of: Boxed, to: Boxed) -> Self {
        Self {
            relation,
            parts: [of, to],
            is_over: false,
        }
    }
}

impl Places for Related {
    fn seek(&mut self, target: DocId) -> DocId {
        super::seek_all(&mut self.parts, target)
    }

    fn enter(&mut self, doc: DocId) {
        super::enter_all(&mut self.parts, doc);
        self.is_over = self.parts[1].next() == NO_MORE;
    }

    fn next(&mut self) -> i32 {
        let [of, to] = &mut self.parts;
        while !self.is_over && of.next() != NO_MORE {
            while is_before(self.relation, to, of) && !self.is_over {
                self.is_over = to.next() == NO_MORE;
            }
            if self.is_over {
                break;
            }
            let is_so = match self.relation {
                Relation::ContainedBy => to.start() <= of.start(),
                Relation::Containing => of.start() <= to.start() && of.end() >= to.end(),
                _ => to.start() <= of.end(),
            };
            if is_so {
                return of.start();
            }
        }
        self.is_over = true;
        NO_MORE
    }

    fn start(&self) -> i32 {
        if self.is_over {
            NO_MORE
        } else {
            self.parts[0].start()
        }
    }

    fn end(&self) -> i32 {
        if self.is_over {
            NO_MORE
        } else {
            self.parts[0].end()
        }
    }

    fn gaps(&self) -> i32 {
        self.parts[0].gaps()
    }

    fn size_hint(&self) -> u32 {
        super::fewest(&self.parts)
    }
}

/// Whether `to` has to go on before it tells anything about `of`.
fn is_before(relation: Relation, to: &Boxed, of: &Boxed) -> bool {
    match relation {
        Relation::ContainedBy | Relation::NotContainedBy => to.end() < of.end(),
        Relation::Containing | Relation::NotContaining => {
            to.start() < of.start() && to.end() < of.end()
        }
        Relation::Overlapping | Relation::NotOverlapping => to.end() < of.start(),
    }
}

/// Those with no place of the other part in them, around them, or that share a position with one.
pub struct Differing {
    relation: Relation,
    of: Boxed,
    to: Boxed,
    /// Whether the other part has no more places that count.
    is_over: bool,
}

impl Differing {
    pub fn new(relation: Relation, of: Boxed, to: Boxed) -> Self {
        Self {
            relation,
            of,
            to,
            is_over: false,
        }
    }
}

impl Places for Differing {
    fn seek(&mut self, target: DocId) -> DocId {
        self.of.seek(target)
    }

    fn enter(&mut self, doc: DocId) {
        self.of.enter(doc);
        self.is_over = self.to.seek(doc) != doc;
        if !self.is_over {
            self.to.enter(doc);
        }
    }

    fn next(&mut self) -> i32 {
        while self.of.next() != NO_MORE {
            while !self.is_over && is_before(self.relation, &self.to, &self.of) {
                self.is_over = self.to.next() == NO_MORE;
            }
            let is_apart = match self.relation {
                _ if self.is_over => true,
                Relation::NotContainedBy => self.of.start() < self.to.start(),
                _ => self.to.start() > self.of.end(),
            };
            if is_apart {
                return self.of.start();
            }
        }
        NO_MORE
    }

    fn start(&self) -> i32 {
        self.of.start()
    }

    fn end(&self) -> i32 {
        self.of.end()
    }

    fn gaps(&self) -> i32 {
        self.of.gaps()
    }

    fn size_hint(&self) -> u32 {
        self.of.size_hint()
    }
}
