//! The documents that wait for the writer's thread. Tantivy lets 10,000 wait, whatever their size, and a document can be
//! hundreds of times its source: each value is kept with its path. Here the size counts too, so a write waits while
//! those before it have the writer's memory.

use std::{
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::Duration,
};

use tantivy::{TantivyDocument, schema::document::Document};

use crate::fields::Indexed;

/// How long a write waits before it goes on anyway. A writer that takes longer for one document has failed, and says so
/// to the write.
const PATIENCE: Duration = Duration::from_secs(60);

/// How many bytes wait.
#[derive(Debug, Default)]
pub(super) struct Queue {
    waiting: Mutex<usize>,
    taken: Condvar,
}

impl Queue {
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
        let waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        let is_full = |waiting: &mut usize| *waiting > 0 && waiting.saturating_add(size) > most;
        let (mut waiting, _) = self
            .taken
            .wait_timeout_while(waiting, patience, is_full)
            .unwrap_or_else(PoisonError::into_inner);
        *waiting = waiting.saturating_add(size);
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
        let mut waiting = self
            .queue
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *waiting = waiting.saturating_sub(self.size);
        self.queue.taken.notify_all();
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
