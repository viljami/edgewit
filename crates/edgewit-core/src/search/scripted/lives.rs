//! What scripts keep between documents, by thread: their values are shared within one and cannot leave it.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use super::live::Live;

/// So many are kept. One that has to go starts over.
const MOST: usize = 4096;

thread_local! {
    static LIVES: RefCell<HashMap<u64, Rc<Live>>> = RefCell::default();
}

/// What the script on a segment that is called `id` keeps, which `start` begins.
pub(super) fn of(id: u64, start: impl FnOnce() -> Live) -> Rc<Live> {
    if let Some(live) = LIVES.with_borrow(|lives| lives.get(&id).cloned()) {
        return live;
    }
    let live = Rc::new(start());
    let gone = LIVES.with_borrow_mut(|lives| {
        let gone = (lives.len() >= MOST).then(|| std::mem::take(lives));
        lives.insert(id, Rc::clone(&live));
        gone
    });
    // What they hold may end other scripts, so not while the map is borrowed.
    drop(gone);
    live
}

/// Forgets what `id` keeps.
pub(super) fn end(id: u64) {
    let gone = LIVES.try_with(|lives| lives.try_borrow_mut().ok()?.remove(&id));
    drop(gone);
}
