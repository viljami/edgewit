//! Watches how far the walks through values go. Java's `hashCode`, `equals` and `toString` go as deep and as long as
//! what they walk through; `l = [l, l]` sixty times over keeps them busy for years.

use std::cell::Cell;

use crate::fault::{Fault, plain, thrown};

/// How deep a walk may go.
const DEEPEST: usize = 500;
/// How many objects one step of a script may walk through, and how many bytes it may write of them.
const LONGEST: usize = 20_000_000;

thread_local! {
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    static SEEN: Cell<usize> = const { Cell::new(0) };
    static STOPPED: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Forgets what an earlier script did.
pub(crate) fn start() {
    DEPTH.set(0);
    SEEN.set(0);
    STOPPED.set(None);
}

/// Counts `more` objects or bytes, and says whether the walk may go on.
pub(crate) fn seen(more: usize) -> bool {
    let seen = SEEN.get().saturating_add(more);
    SEEN.set(seen);
    if seen > LONGEST && STOPPED.get().is_none() {
        STOPPED.set(Some(false));
    }
    STOPPED.get().is_none()
}

/// Counts a text of `bytes` that is written as a part of an object, and says whether to write it.
pub(crate) fn written(bytes: usize) -> bool {
    DEPTH.get() == 0 || seen(bytes)
}

/// Does `with` one level deeper in a value, or gives `T`'s blank when the walk has to stop.
pub(crate) fn deeper<T: Default>(with: impl FnOnce() -> T) -> T {
    let depth = DEPTH.get();
    if depth >= DEEPEST && STOPPED.get().is_none() {
        STOPPED.set(Some(true));
    }
    if !seen(1) {
        return T::default();
    }
    DEPTH.set(depth + 1);
    let result = with();
    DEPTH.set(depth);
    result
}

/// Ends a step of a script.
///
/// # Errors
///
/// A walk in it that went too deep or too far.
pub(crate) fn ended() -> Result<(), Fault> {
    SEEN.set(0);
    match STOPPED.take() {
        None => Ok(()),
        Some(true) => Err(plain("StackOverflowError")),
        Some(false) => {
            let why =
                "[script] Data too large, an object of the script is larger than a step may read";
            Err(thrown("CircuitBreakingException", why))
        }
    }
}
