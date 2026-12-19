//! Searchers pinned for a scroll or a point in time: while a search runs inside [`with`], a shard named in the pins
//! answers [`Shard::searcher`](crate::shard::Shard::searcher) with its pinned searcher, which sees the shard as it was
//! when the context was opened, instead of the last refresh. The pins live in a thread-local, because a search runs
//! on one blocking thread from start to end.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
};

/// Searchers by shard directory.
pub type Pins = HashMap<PathBuf, tantivy::Searcher>;

thread_local! {
    static PINNED: RefCell<Pins> = RefCell::new(HashMap::new());
}

/// Runs `search` with `pins` in force on this thread, and puts back what was in force before.
pub fn with<T>(pins: &Pins, search: impl FnOnce() -> T) -> T {
    let before = PINNED.with(|pinned| std::mem::replace(&mut *pinned.borrow_mut(), pins.clone()));
    let result = search();
    PINNED.with(|pinned| *pinned.borrow_mut() = before);
    result
}

/// The searcher pinned for the shard in `dir`, if a context in force pins it.
#[must_use]
pub fn get(dir: &Path) -> Option<tantivy::Searcher> {
    PINNED.with(|pinned| pinned.borrow().get(dir).cloned())
}

#[cfg(test)]
mod tests;
