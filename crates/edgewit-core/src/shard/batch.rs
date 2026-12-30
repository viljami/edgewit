//! One batch of writes to a shard, before and while it reaches the WAL.

use std::{
    borrow::Cow,
    collections::HashMap,
    time::{Duration, Instant},
};

use super::{Outcome, Written, watch};
use crate::{
    error::IndexError,
    if_version::External,
    store::StoredDoc,
    wal::{Op, Record},
};

/// Decides a write from the document's current state (`None`: absent).
pub type Decide<'a> = Box<dyn FnOnce(Option<&StoredDoc>) -> Result<Change, IndexError> + 'a>;

/// What a write does to the document, decided from its current state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Store this source.
    Index(String),
    Delete,
    /// Nothing: `_update` found the document already as asked.
    Noop,
    /// The change, unless it is late by the version that another system gave it (ADR 0303).
    Versioned(Box<(External, Change)>),
}

/// One write: the document's id, the decision made from its current state, and whether Edgewit generated the id for
/// this write (ADR 0083). A generated id is new, so the write skips looking the id up and deleting an older document.
pub struct Write<'a> {
    pub id: String,
    pub decide: Decide<'a>,
    pub generated: bool,
    /// The custom `routing` an indexed document keeps (ADR 0097).
    pub routing: Option<String>,
    /// Whether the document keeps the routing it has when `routing` is `None`.
    pub keeps_routing: bool,
    /// Whether it changes a part of the document, which counts as a read too.
    pub reads: bool,
}

impl<'a> Write<'a> {
    /// A write to an id the client gave.
    #[must_use]
    pub fn new(id: String, decide: Decide<'a>) -> Self {
        Self {
            id,
            decide,
            generated: false,
            routing: None,
            keeps_routing: false,
            reads: false,
        }
    }

    /// The write with another decision.
    #[must_use]
    pub fn with<'b>(&self, decide: Decide<'b>) -> Write<'b> {
        Write {
            id: self.id.clone(),
            decide,
            generated: self.generated,
            routing: self.routing.clone(),
            keeps_routing: self.keeps_routing,
            reads: self.reads,
        }
    }

    /// The write, with the custom `routing` the document keeps when it is indexed (ADR 0097).
    #[must_use]
    pub fn routed(mut self, routing: Option<String>) -> Self {
        self.routing = routing;
        self
    }

    /// The write, of a document that keeps the routing it has unless another was given.
    #[must_use]
    pub fn keeping_routing(mut self) -> Self {
        self.keeps_routing = true;
        self
    }

    /// The write, as that of an `_update`: it reads the document, which keeps its routing.
    #[must_use]
    pub fn updating(mut self) -> Self {
        self.reads = true;
        self.keeping_routing()
    }
}

/// The operations of one [`super::Shard::write_all`] call before they reach the WAL.
#[derive(Default)]
pub(super) struct Batch {
    /// The shard's primary term.
    pub term: u64,
    pub records: Vec<Record>,
    /// Whether each record's id was generated, in the order of `records`.
    pub generated: Vec<bool>,
    /// The state each written id is left in; `None` for a delete.
    pub docs: HashMap<String, Option<StoredDoc>>,
    /// The version of each id deleted in this batch.
    pub deleted: HashMap<String, u64>,
    /// The writes the watcher wants, when it wants this batch's.
    pub seen: Option<Vec<super::watch::Seen>>,
    /// The documents that updates read: whether each was there, and how long it took.
    pub read: Vec<(bool, Duration)>,
}

impl super::Inner {
    /// `doc` as requests see it: without what the mappings leave out of `_source` (ADR 0365).
    fn seen<'a>(&self, doc: Option<&'a StoredDoc>) -> Option<Cow<'a, StoredDoc>> {
        let (doc, source) = (doc?, &self.mappings.source);
        if source.is_whole() {
            return Some(Cow::Borrowed(doc));
        }
        let mut seen = doc.clone();
        seen.source = source.text(&doc.source).into_owned();
        Some(Cow::Owned(seen))
    }

    /// Decides one operation of a batch against the state so far and queues its WAL record.
    /// A generated id is new: no lookup, no tombstone (ADR 0083).
    pub(super) fn plan(&mut self, batch: &mut Batch, op: Write<'_>) -> Result<Written, IndexError> {
        let Write {
            id,
            decide,
            generated,
            routing,
            keeps_routing,
            reads,
        } = op;
        let since = reads.then(Instant::now);
        let current = match batch.docs.get(&id) {
            Some(doc) => doc.clone(),
            None if generated => None,
            None => self.current(&id)?,
        };
        if let Some(since) = since {
            batch.read.push((current.is_some(), since.elapsed()));
        }
        let routing = match (routing, &current) {
            (None, Some(current)) if keeps_routing => current.routing.clone(),
            (given, _) => given,
        };
        let (external, change) = match decide(self.seen(current.as_ref()).as_deref())? {
            Change::Versioned(versioned) => (Some(versioned.0), versioned.1),
            change => (None, change),
        };
        let (op, source) = match change {
            Change::Noop | Change::Versioned(_) => {
                let current = current.as_ref();
                return Ok(Written {
                    outcome: Outcome::Noop,
                    version: current.map_or(0, |doc| doc.version),
                    seq_no: current.map_or(0, |doc| doc.seq_no),
                    primary_term: current.map_or(0, |_| batch.term),
                    copies: 0,
                });
            }
            Change::Index(source) => (Op::Index, Some(source)),
            Change::Delete => (Op::Delete, None),
        };
        let previous = match &current {
            Some(doc) => Some(doc.version),
            None => match batch.deleted.get(&id) {
                Some(version) => Some(*version),
                None if generated => None,
                None => self.tombstone(&id),
            },
        };
        let version = match external {
            Some(external) => external.after(&id, previous)?,
            None => previous.map_or(1, |version| version + 1),
        };
        let outcome = match (op, &current) {
            (Op::Index, None) => Outcome::Created,
            (Op::Index, Some(_)) => Outcome::Updated,
            (Op::Delete, Some(_)) => Outcome::Deleted,
            (Op::Delete, None) => Outcome::NotFound,
        };
        let seq_no = self.next_seq_no + batch.records.len() as u64;
        // A delete keeps its routing too: a follower index needs it to find the shard (ADR 0097).
        let doc = source.clone().map(|source| StoredDoc {
            source,
            version,
            seq_no,
            routing: routing.clone(),
        });
        if doc.is_none() {
            batch.deleted.insert(id.clone(), version);
        }
        let written = Written {
            outcome,
            version,
            seq_no,
            primary_term: batch.term,
            copies: 1,
        };
        if let Some(seen) = batch.seen.as_mut().filter(|_| outcome != Outcome::NotFound) {
            seen.push(watch::Seen::new(
                &id,
                current.as_ref(),
                source.as_ref(),
                &written,
            ));
        }
        batch.docs.insert(id.clone(), doc);
        batch.generated.push(generated);
        batch.records.push(Record {
            seq_no,
            op,
            id,
            version,
            source,
            routing,
        });
        Ok(written)
    }
}
