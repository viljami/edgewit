//! The memory searches may use together (ADR 0103): OpenSearch's request circuit breaker. A search counts what its
//! aggregations and hits keep, and fails with OpenSearch's `circuit_breaking_exception` before the node runs out of
//! memory.
//!
//! A search runs on one thread, so growth is counted there ([`grew`]) at the cost of an addition, and joins the
//! node's total when the search asks whether it may go on ([`Charge::check`]). The sizes are estimates.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/circuit-breaker/>

use std::{
    cell::Cell,
    sync::atomic::{AtomicU64, Ordering},
};

use serde_json::{Map, Value};

use crate::{
    error::{ErrorKind, IndexError},
    meter, stop, units,
};

/// The most bytes every running search may keep together; no limit until the node sets one.
static LIMIT: AtomicU64 = AtomicU64::new(u64::MAX);
/// The bytes the running searches keep.
static USED: AtomicU64 = AtomicU64::new(0);
/// How many searches were refused since the node started.
static REFUSED: AtomicU64 = AtomicU64::new(0);

/// How much a thread's search may grow between two looks at the limit.
const STEP: u64 = 1 << 20;

thread_local! {
    /// How many charges are open on this thread, one inside the other.
    static OPEN: Cell<usize> = const { Cell::new(0) };
    /// What this thread's search grew by since its last [`Charge::check`].
    static GROWN: Cell<u64> = const { Cell::new(0) };
    /// Whether that growth passed the limit, so the search must stop growing before its next check.
    static TRIPPED: Cell<bool> = const { Cell::new(false) };
}

/// Sets this node's `indices.breaker.request.limit`, in bytes.
pub fn set_limit(bytes: u64) {
    LIMIT.store(bytes, Ordering::Relaxed);
}

/// The limit, the bytes the running searches keep, and how many searches were refused, as `_nodes/stats` shows them.
#[must_use]
pub fn stats() -> (u64, u64, u64) {
    (
        LIMIT.load(Ordering::Relaxed),
        USED.load(Ordering::Relaxed),
        REFUSED.load(Ordering::Relaxed),
    )
}

/// Counts `bytes` this thread's search now keeps. Outside a search nothing is counted.
pub fn grew(bytes: usize) {
    if OPEN.get() == 0 {
        return;
    }
    let before = GROWN.get();
    let after = before.saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
    GROWN.set(after);
    if after / STEP != before / STEP && over(USED.load(Ordering::Relaxed).saturating_add(after)) {
        TRIPPED.set(true);
    }
}

/// Whether this thread's search is past the limit: it must keep nothing more, and its next [`Charge::check`] fails.
#[must_use]
pub fn tripped() -> bool {
    TRIPPED.get()
}

/// Whether `bytes` more would take this thread's search past the limit: it then fails as if it had them.
pub fn refuses(bytes: usize) -> bool {
    let more = u64::try_from(bytes).unwrap_or(u64::MAX);
    let used = USED.load(Ordering::Relaxed).saturating_add(GROWN.get());
    let is_over = OPEN.get() > 0 && over(used.saturating_add(more));
    if is_over {
        GROWN.set(GROWN.get().saturating_add(more));
        TRIPPED.set(true);
    }
    is_over
}

fn over(bytes: u64) -> bool {
    bytes > LIMIT.load(Ordering::Relaxed)
}

/// The bytes one search keeps, given back when it is dropped. One opened inside another, on the same thread, counts
/// on its own.
#[derive(Debug)]
pub struct Charge {
    held: AtomicU64,
    /// What the search around this one had grown by.
    outer: u64,
}

impl Charge {
    #[must_use]
    pub fn new() -> Self {
        OPEN.set(OPEN.get() + 1);
        let outer = GROWN.replace(0);
        USED.fetch_add(outer, Ordering::Relaxed);
        Self {
            held: AtomicU64::new(outer),
            outer,
        }
    }

    /// Adds this thread's growth to the node's total.
    ///
    /// # Errors
    ///
    /// OpenSearch's `circuit_breaking_exception`, naming `what` grew, when the total passes the limit, and
    /// `task_cancelled_exception` when nobody waits for the search any more.
    pub fn check(&self, what: &str) -> Result<(), IndexError> {
        let grown = GROWN.replace(0);
        meter::note(grown);
        self.held.fetch_add(grown, Ordering::Relaxed);
        let used = USED
            .fetch_add(grown, Ordering::Relaxed)
            .saturating_add(grown);
        stop::check()?;
        if TRIPPED.replace(false) || over(used) {
            REFUSED.fetch_add(1, Ordering::Relaxed);
            return Err(too_large(what, used, LIMIT.load(Ordering::Relaxed)));
        }
        Ok(())
    }

    /// The bytes this search keeps, as of its last check.
    #[must_use]
    pub fn held(&self) -> u64 {
        self.held.load(Ordering::Relaxed)
    }

    /// Gives back `bytes` of what this search holds, once it let go of them.
    pub fn release(&self, bytes: u64) {
        let bytes = bytes.min(self.held());
        self.held.fetch_sub(bytes, Ordering::Relaxed);
        USED.fetch_sub(bytes, Ordering::Relaxed);
    }

    /// Ends the counting and keeps what was counted so far held, for as long as the answer lives. The search around this
    /// one counts again from here on.
    #[must_use]
    pub fn keep(self) -> Held {
        let own = self.held().saturating_sub(self.outer);
        USED.fetch_add(own, Ordering::Relaxed);
        Held(own)
    }
}

/// Counts `bytes` that `what` keeps outside a search, until the answer is dropped.
///
/// # Errors
///
/// OpenSearch's `circuit_breaking_exception` when the node's total would pass the limit. Nothing is counted then.
pub fn hold(bytes: usize, what: &str) -> Result<Held, IndexError> {
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    let used = USED.fetch_add(bytes, Ordering::Relaxed);
    let (held, used) = (Held(bytes), used.saturating_add(bytes));
    if over(used) {
        REFUSED.fetch_add(1, Ordering::Relaxed);
        return Err(too_large(what, used, LIMIT.load(Ordering::Relaxed)));
    }
    Ok(held)
}

/// Bytes that count against the limit until this is dropped, on whatever thread.
#[derive(Debug)]
pub struct Held(u64);

impl Drop for Held {
    fn drop(&mut self) {
        USED.fetch_sub(self.0, Ordering::Relaxed);
    }
}

impl Default for Charge {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        OPEN.set(OPEN.get().saturating_sub(1));
        USED.fetch_sub(self.held(), Ordering::Relaxed);
        GROWN.set(self.outer);
        TRIPPED.set(false);
    }
}

fn too_large(what: &str, used: u64, limit: u64) -> IndexError {
    IndexError::of(
        ErrorKind::CircuitBreakingException,
        format!(
            "[request] Data too large, data for [{what}] would be [{used}/{}], which is larger than the limit of \
             [{limit}/{}]",
            units::bytes_text(used),
            units::bytes_text(limit)
        ),
    )
    .with_metadata("bytes_wanted", used.to_string())
    .with_metadata("bytes_limit", limit.to_string())
    .with_metadata("durability", "TRANSIENT")
}

/// About how many bytes `value` keeps.
#[must_use]
pub fn size_of(value: &Value) -> usize {
    match value {
        Value::Array(items) => VALUE + items.iter().map(size_of).sum::<usize>(),
        Value::Object(fields) => size_of_map(fields),
        _ => shallow(value),
    }
}

/// About how many bytes `value` keeps until it is sent: itself, and its text, which moves to a place of twice the size
/// whenever it is full.
#[must_use]
pub fn size_sent(value: &Value) -> usize {
    size_of(value) + 2 * written(value)
}

/// About how long the text of `value` is.
fn written(value: &Value) -> usize {
    match value {
        Value::String(string) => string.len() + 3,
        Value::Array(items) => 3 + items.iter().map(written).sum::<usize>(),
        Value::Object(fields) => {
            let fields = fields.iter();
            3 + fields
                .map(|(name, value)| name.len() + 3 + written(value))
                .sum::<usize>()
        }
        _ => 6,
    }
}

/// About how many bytes a map of `fields` keeps.
#[must_use]
pub fn size_of_map(fields: &Map<String, Value>) -> usize {
    VALUE
        + map(fields.len())
        + fields
            .iter()
            .map(|(name, value)| text(name) + size_of(value) - VALUE)
            .sum::<usize>()
}

/// About how many bytes `value` keeps besides what the values inside it keep: a list's places for them, or a map's
/// places and names.
#[must_use]
pub fn shallow(value: &Value) -> usize {
    VALUE
        + match value {
            Value::String(string) => text(string),
            Value::Array(items) => items.len() * VALUE,
            Value::Object(fields) => {
                map(fields.len()) + fields.keys().map(|name| text(name)).sum::<usize>()
            }
            _ => 0,
        }
}

/// About what a shown bucket keeps besides the buckets inside it, which were counted as they were made.
#[must_use]
pub fn bucket(fields: &Map<String, Value>) -> usize {
    VALUE
        + map(fields.len())
        + fields
            .iter()
            .map(|(name, value)| text(name) + shallow(value))
            .sum::<usize>()
}

/// A value itself, without what it points to.
const VALUE: usize = std::mem::size_of::<Value>();
/// What one part of an ordered map keeps: it has room for eleven entries from the start, and is half full on average.
const MAP_PART: usize = 640;

/// What an ordered map of `entries` names and values keeps besides the names' text.
fn map(entries: usize) -> usize {
    if entries == 0 {
        0
    } else {
        MAP_PART * (1 + entries / 6)
    }
}

/// What a text of its own keeps: its bytes, rounded up as the allocator does.
fn text(text: &str) -> usize {
    (text.len() + 16) & !15
}

/// What an entry of an ordered map with few entries keeps besides its key's text and its value.
pub const ENTRY: usize = 64;

#[cfg(test)]
mod tests;
