//! The documents that wait for the writer's thread. Tantivy lets 10,000 wait, whatever their size, and a document can be
//! hundreds of times its source: each value is kept with its path. Here the size counts too, so a write waits while
//! those before it have the writer's memory.

use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use tantivy::{TantivyDocument, schema::document::Document};

use crate::fields::Indexed;

/// How long a write waits before it goes on anyway. A writer that takes longer for one document has failed, and says so
/// to the write.
const PATIENCE: Duration = Duration::from_secs(60);

/// What waits.
#[derive(Debug, Default)]
struct Waiting {
    /// The bytes of the documents in the queue.
    bytes: usize,
    /// How many writes wait for room.
    writes: usize,
}

impl Waiting {
    fn is_full(&self, size: usize, most: usize) -> bool {
        self.bytes > 0 && self.bytes.saturating_add(size) > most
    }
}

/// How many bytes wait.
#[derive(Debug, Default)]
pub(super) struct Queue {
    waiting: Mutex<Waiting>,
    taken: Condvar,
}

impl Queue {
    /// Whether a document of `size` bytes has to wait before it may [`Queue::enter`].
    pub fn is_full(&self, size: usize, most: usize) -> bool {
        self.lock().is_full(size, most)
    }

    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts `document` of `size` bytes in the queue once those in it leave it room among `most` bytes. An empty queue takes
    /// any.
    pub fn enter(self: &Arc<Self>, document: TantivyDocument, size: usize, most: usize) -> Queued {
        self.enter_within(PATIENCE, document, size, most)
    }

    fn enter_within(
        self: &Arc<Self>,
        patience: Duration,
        document: TantivyDocument,
        size: usize,
        most: usize,
    ) -> Queued {
        let is_full =
            |waiting: &mut Waiting| waiting.bytes > 0 && waiting.bytes.saturating_add(size) > most;
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.writes += 1;
        let (mut waiting, _) = self
            .taken
            .wait_timeout_while(waiting, patience, is_full)
            .unwrap_or_else(PoisonError::into_inner);
        waiting.writes -= 1;
        waiting.bytes = waiting.bytes.saturating_add(size);
        Queued {
            document,
            _place: Place {
                queue: Arc::clone(self),
                size,
            },
        }
    }
}

/// The bytes of a document in the queue, until the writer takes it or goes away.
struct Place {
    queue: Arc<Queue>,
    size: usize,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut waiting = self.queue.lock();
        waiting.bytes = waiting.bytes.saturating_sub(self.size);
        // To wake no one costs a call to the kernel too, for every document.
        if waiting.writes > 0 {
            self.queue.taken.notify_all();
        }
    }
}

/// A document in the queue.
pub(super) struct Queued {
    document: TantivyDocument,
    _place: Place,
}

impl Document for Queued {
    type Value<'a> = <TantivyDocument as Document>::Value<'a>;
    type FieldsValuesIter<'a> = <TantivyDocument as Document>::FieldsValuesIter<'a>;

    fn iter_fields_and_values(&self) -> Self::FieldsValuesIter<'_> {
        self.document.iter_fields_and_values()
    }

    /// The writer calls this when it takes the document.
    fn into_tantivy_document(self) -> TantivyDocument {
        self.document
    }
}

/// About how many bytes `values` take in a document.
pub(super) fn size(values: &[(String, Indexed)]) -> usize {
    let of = |value: &Indexed| match value {
        Indexed::Keyword(text) | Indexed::Column(text) | Indexed::Text(text, _) => text.len(),
        Indexed::Version(version) => version.shown().len() + version.key().len(),
        Indexed::Range(range) => range.len(),
        Indexed::Shape(shape) => shape.code.len(),
        Indexed::Vector { vector, .. } => size_of_val(vector.as_slice()),
        _ => size_of::<u64>(),
    };
    values
        .iter()
        .map(|(path, value)| path.len() + of(value))
        .sum()
}

#[cfg(test)]
mod tests;
