//! Of which documents each object of a `nested` field has one value of a field, or none has any: read from `_source` once,
//! and remembered for as long as the segment is searched.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use tantivy::{DocAddress, DocId, SegmentReader, index::SegmentId};

use super::Plan;
use crate::{
    error::IndexError,
    fields,
    search::{
        column::Columns,
        compile::Context,
        nested::{Nested, objects},
    },
};

/// The most objects of a document whose values are looked at at once.
const MOST: usize = 64;
/// How many fields of segments are remembered, and in how many bytes, before all are forgotten.
const FIELDS: usize = 1024;
const BYTES: usize = 16 << 20;

type Bits = Arc<[AtomicU64]>;

/// What is known of one field of a segment.
pub struct Proven {
    /// A bit for each document that was read.
    read: Bits,
    /// A bit for each whose objects have a value each, or none any.
    aligned: Bits,
}

impl Proven {
    pub fn of(reader: &SegmentReader, field: &str) -> Self {
        type Known = BTreeMap<(SegmentId, String), (Bits, Bits)>;
        static KNOWN: Mutex<Known> = Mutex::new(BTreeMap::new());
        let words = reader.max_doc().div_ceil(64);
        let bits = || (0..words).map(|_| AtomicU64::new(0)).collect::<Bits>();
        let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes = |bits: &Bits| 2 * size_of_val(&**bits);
        if known.len() >= FIELDS
            || known.values().map(|(read, _)| bytes(read)).sum::<usize>() >= BYTES
        {
            known.clear();
        }
        let key = (reader.segment_id(), field.to_owned());
        let (read, aligned) = known.entry(key).or_insert_with(|| (bits(), bits()));
        Self {
            read: Arc::clone(read),
            aligned: Arc::clone(aligned),
        }
    }

    /// Whether the values of `doc` are aligned, or `None` when it was not read yet.
    pub fn known(&self, doc: DocId) -> Option<bool> {
        let is_set = |bits: &Bits, order| {
            let word = bits[doc as usize / 64].load(order);
            word >> (doc % 64) & 1 == 1
        };
        // `read` is set last, so what it promises can be seen.
        is_set(&self.read, Ordering::Acquire).then(|| is_set(&self.aligned, Ordering::Relaxed))
    }

    fn learn(&self, doc: DocId, is_aligned: bool) {
        let (word, bit) = (doc as usize / 64, 1 << (doc % 64));
        if is_aligned {
            self.aligned[word].fetch_or(bit, Ordering::Relaxed);
        }
        self.read[word].fetch_or(bit, Ordering::Release);
    }
}

/// Reads the objects of the document at `at` and remembers in `proven` which fields of `plan` are aligned.
///
/// # Errors
///
/// Any failure to read the document.
pub fn learn(
    ctx: &Context<'_>,
    nested: &Nested,
    plan: &Plan,
    proven: &[Proven],
    columns: &[Columns],
    at: DocAddress,
) -> Result<(), IndexError> {
    let (of, source) = objects::document(ctx, at)?;
    let mut objects = Vec::new();
    objects::objects_at(&source, &nested.path, &mut objects);
    let deeper = objects::nested_in(ctx.mappings, &nested.path);
    // How many values each object has of each field.
    let mut counts = vec![vec![0_usize; objects.len()]; plan.fields.len()];
    for (place, object) in objects.iter().enumerate() {
        for (path, _) in fields::of_object(ctx.mappings, &nested.path, object, &deeper) {
            if let Some(field) = plan.fields.iter().position(|field| *field == path) {
                counts[field][place] += 1;
            }
        }
    }
    let is_whole = of.is_whole() && objects.len() <= MOST;
    for ((counts, proven), columns) in counts.iter().zip(proven).zip(columns) {
        let held = columns.count(at.doc_id);
        let without = held == 0 && counts.iter().all(|count| *count == 0);
        let one_each = held == objects.len() && counts.iter().all(|count| *count == 1);
        proven.learn(
            at.doc_id,
            is_whole && columns.is_one() && (without || one_each),
        );
    }
    Ok(())
}
