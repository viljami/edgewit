//! The updates by a script among the operations of a `_bulk` (ADR 0486). What a script adds to the mappings is known only
//! once it has run on its document, which the operations before it may have changed: the batch then stops, the mappings
//! get the new fields, and the rest of the batch goes on from there.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use serde_json::{Map, Value};

use super::{Operation, Payload};
use crate::{
    catalog::IndexMeta,
    document::{Routed, Rules},
    engine::Engine,
    error::IndexError,
    if_match::IfMatch,
    shard::{Change, Decide, Shard, Write, Written},
    update::{Seen, UpdateRequest},
};

/// One operation on a shard.
pub(super) struct Step {
    pub write: Write<'static>,
    /// What an update by a script is decided with, as often as it takes.
    pub again: Option<Again>,
}

/// An update by a script.
pub(super) struct Again {
    request: UpdateRequest,
    id: String,
    routing: Option<String>,
    if_match: IfMatch,
    seen: Option<Seen>,
}

/// The document that needs new fields in the mappings, which stops a batch.
type Wanted = Rc<RefCell<Option<Map<String, Value>>>>;

/// A decision that is gone once it was made.
type Slot = Rc<RefCell<Option<Decide<'static>>>>;

impl Again {
    /// The update by a script that `payload`, the one of `operation`, asks for.
    pub fn of(payload: &Payload, operation: &Operation, seen: Option<&Seen>) -> Option<Self> {
        let Payload::Update(request) = payload else {
            return None;
        };
        request.script.as_ref()?;
        Some(Self {
            request: (**request).clone(),
            id: operation.id.clone()?,
            routing: operation.routing.clone(),
            if_match: operation.if_match,
            seen: seen.cloned(),
        })
    }

    fn decide(&self, meta: &IndexMeta, term: u64, wanted: &Wanted) -> Decide<'static> {
        let (request, id) = (self.request.clone(), self.id.clone());
        let (routing, seen) = (self.routing.clone(), self.seen.clone());
        let (index, wanted) = (meta.clone(), Rc::clone(wanted));
        let decide = Box::new(move |current: Option<&_>| {
            let rules = Rules::of(&index).routed_by(routing.as_deref());
            let names = (index.name.as_str(), index.uuid.as_str());
            let change = request.change_through(&rules, (&id, current), names, |document| {
                if index.mappings.dynamic_fields(&document)?.is_none() {
                    return Ok(Some(document));
                }
                *wanted.borrow_mut() = Some(document);
                Ok(None)
            })?;
            if let Some(seen) = seen.filter(|_| wanted.borrow().is_none()) {
                seen.keep(&change, current);
            }
            Ok(change)
        });
        self.if_match.guard(meta, &self.id, term, decide)
    }
}

/// Writes `ops` to `shard` of the index `meta`, in their order; one result each.
pub(super) fn write(
    engine: &Engine,
    meta: &Arc<IndexMeta>,
    shard: &Arc<Shard>,
    ops: Vec<Step>,
) -> Vec<Result<Written, IndexError>> {
    if ops.iter().all(|op| op.again.is_none()) {
        return shard.write_all(ops.into_iter().map(|op| op.write).collect());
    }
    let (mut meta, mut shard) = (Arc::clone(meta), Arc::clone(shard));
    let mut results = Vec::with_capacity(ops.len());
    let mut left = ops;
    loop {
        let (mut done, wanted) = round(&meta, &shard, &mut left);
        let Some(document) = wanted else {
            results.extend(done);
            return results;
        };
        let op = &left[0].write;
        match engine
            .map_dynamic(&meta, &op.id, Routed::Part, &document)
            .and_then(|_| engine.index(&meta.name))
            .and_then(|mapped| {
                shard = engine.shard_routed(&mapped, &op.id, op.routing.as_deref())?;
                Ok(mapped)
            }) {
            Ok(mapped) => meta = Arc::new(mapped),
            Err(error) => {
                done.push(Err(error));
                left.remove(0);
            }
        }
        results.extend(done);
    }
}

/// What became of operations, in their order.
type Done = Vec<Result<Written, IndexError>>;

/// Writes `left` up to the first operation that needs new fields: the results, and the document of that operation, which
/// is then the first one `left`.
fn round(
    meta: &IndexMeta,
    shard: &Shard,
    left: &mut Vec<Step>,
) -> (Done, Option<Map<String, Value>>) {
    let wanted = Wanted::default();
    let term = shard.primary_term();
    let mut slots: Vec<Slot> = Vec::with_capacity(left.len());
    let mut writes = Vec::with_capacity(left.len());
    for Step { write, again } in left.iter_mut() {
        if let Some(again) = again {
            write.decide = again.decide(meta, term, &wanted);
        }
        let decide = std::mem::replace(&mut write.decide, Box::new(|_| Ok(Change::Noop)));
        let slot: Slot = Rc::new(RefCell::new(Some(decide)));
        slots.push(Rc::clone(&slot));
        let wanted = Rc::clone(&wanted);
        writes.push(write.with(Box::new(move |current| {
            if wanted.borrow().is_some() {
                return Ok(Change::Noop);
            }
            let decide = slot.borrow_mut().take();
            decide.map_or(Ok(Change::Noop), |decide| decide(current))
        })));
    }
    let mut done = shard.write_all(writes);
    let wanted = wanted.take();
    if wanted.is_some() {
        // The last one that was decided is the one that wants the fields.
        let ran = slots.iter().filter(|slot| slot.borrow().is_none()).count();
        let before = ran.saturating_sub(1);
        done.truncate(before);
        for (op, slot) in left.iter_mut().zip(slots) {
            if let Some(decide) = slot.take() {
                op.write.decide = decide;
            }
        }
        left.drain(..before);
    }
    (done, wanted)
}
