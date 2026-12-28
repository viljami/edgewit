//! When a search must stop (ADR 0115): at its `timeout`, answering what it found by then, and when nobody waits for
//! its answer any more. A search runs on one thread, so its clock and its [`Signal`] live in thread-locals, as its
//! memory does ([`crate::breaker`]), and are read wherever a search may run long.
//!
//! A loop that stops early asks [`now`] (or [`Pace::late`], once in a while), which marks the search late. From then
//! on what the query finds may be wrong, since a `must_not` clause may have stopped too: a collector takes no document
//! once [`late`] says so.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use std::{
    cell::{Cell, RefCell},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{
    error::{ErrorKind, IndexError},
    meter,
};

/// Tells a search on another thread that nobody waits for its answer.
#[derive(Debug, Clone, Default)]
pub struct Signal {
    own: Arc<AtomicBool>,
    /// The one of the search that this is a part of.
    outer: Option<Arc<AtomicBool>>,
}

impl Signal {
    /// A signal for one of the searches of this thread, which also stops when the thread's own signal says so.
    #[must_use]
    pub fn inner() -> Self {
        Self {
            own: Arc::default(),
            outer: Some(SIGNAL.with_borrow(|signal| Arc::clone(&signal.own))),
        }
    }

    pub fn stop(&self) {
        self.own.store(true, Ordering::Relaxed);
    }

    /// Whether [`Self::stop`] was called.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.own.load(Ordering::Relaxed)
    }
}

/// Until when a search looks for documents, and until when it reduces and shows what it found.
#[derive(Debug, Clone, Copy)]
struct Clock {
    find: Instant,
    show: Instant,
}

thread_local! {
    static SIGNAL: RefCell<Signal> = RefCell::default();
    static CLOCK: Cell<Option<Clock>> = const { Cell::new(None) };
    static LATE: Cell<bool> = const { Cell::new(false) };
    /// Why the search failed where it could not say so, and whether it was late before.
    static FAILED: RefCell<Option<(IndexError, bool)>> = const { RefCell::new(None) };
}

/// The least time a late search gets to show what it found.
const SHOW: Duration = Duration::from_millis(500);

/// How long after its `timeout` a search may still reduce and show what it found.
#[must_use]
pub fn grace(timeout: Duration) -> Duration {
    (timeout / 2).max(SHOW)
}

/// Puts a thread's clock and signal back as they were, also when a search panics: its thread runs other searches.
struct Before {
    signal: Option<Signal>,
    clock: Option<Clock>,
    late: bool,
    failed: Option<(IndexError, bool)>,
}

impl Drop for Before {
    fn drop(&mut self) {
        if let Some(signal) = self.signal.take() {
            SIGNAL.set(signal);
        }
        CLOCK.set(self.clock);
        LATE.set(self.late);
        FAILED.set(self.failed.take());
    }
}

/// Runs `search`, whose searches stop once `signal` says so.
pub fn listening<T>(signal: &Signal, search: impl FnOnce() -> T) -> T {
    let _before = Before {
        signal: Some(SIGNAL.replace(signal.clone())),
        clock: CLOCK.take(),
        late: LATE.take(),
        failed: FAILED.take(),
    };
    search()
}

/// Runs `search` for at most `timeout`: its result, and whether it stopped early. A search inside another shares the
/// outer one's time, or what is left to show its results when it was late already.
pub fn within<T>(timeout: Option<Duration>, search: impl FnOnce() -> T) -> (T, bool) {
    let outer = CLOCK.get();
    let own = timeout.and_then(|timeout| {
        let find = Instant::now().checked_add(timeout)?;
        let show = find.checked_add(grace(timeout))?;
        Some(Clock { find, show })
    });
    let left = outer.map(|clock| {
        if late() {
            Clock {
                find: clock.show,
                ..clock
            }
        } else {
            clock
        }
    });
    let clock = match (own, left) {
        (Some(own), Some(left)) => Some(Clock {
            find: own.find.min(left.find),
            show: own.show.min(left.show),
        }),
        (own, left) => own.or(left),
    };
    run(clock, search)
}

/// Runs `reduce`, which reduces and shows what other nodes found within `timeout`: its result, and whether it stopped
/// early.
pub fn showing<T>(timeout: Option<Duration>, reduce: impl FnOnce() -> T) -> (T, bool) {
    let clock = timeout
        .and_then(|timeout| Instant::now().checked_add(grace(timeout)))
        .map(|show| Clock { find: show, show });
    run(clock, reduce)
}

fn run<T>(clock: Option<Clock>, search: impl FnOnce() -> T) -> (T, bool) {
    let mut before = Before {
        signal: None,
        clock: CLOCK.replace(clock),
        late: LATE.take(),
        failed: FAILED.take(),
    };
    let result = search();
    let stopped = late();
    // Whoever checks next learns why it failed.
    if let Some((error, _)) = FAILED.take() {
        before.failed.get_or_insert((error, before.late));
    }
    // What stopped a search inside another left the other's answer short too.
    before.late |= stopped && before.clock.is_some();
    drop(before);
    (result, stopped)
}

fn cancelled() -> bool {
    SIGNAL.with_borrow(|signal| {
        let outer = signal.outer.as_ref();
        signal.is_stopped() || outer.is_some_and(|outer| outer.load(Ordering::Relaxed))
    })
}

/// Whether this thread's search stopped looking: it must take no more documents.
#[must_use]
pub fn late() -> bool {
    LATE.get()
}

fn past(until: impl FnOnce(Clock) -> Instant) -> bool {
    meter::note(0);
    let past = late()
        || cancelled()
        || CLOCK
            .get()
            .is_some_and(|clock| Instant::now() >= until(clock));
    if past {
        LATE.set(true);
    }
    past
}

/// Whether this thread's search must stop looking for documents now; it is [`late`] from then on.
#[must_use]
pub fn now() -> bool {
    past(|clock| clock.find)
}

/// Whether this thread's search must stop reducing and showing what it found.
#[must_use]
pub fn shown() -> bool {
    let over = cancelled()
        || CLOCK
            .get()
            .is_some_and(|clock| Instant::now() >= clock.show);
    if over {
        LATE.set(true);
    }
    over
}

/// Ends this thread's search with `error`, from where no error can be returned, such as the score of a document: the
/// search takes no more documents, and the next [`check`] returns the first such error.
pub fn fail(error: IndexError) {
    FAILED.with_borrow_mut(|failed| {
        failed.get_or_insert((error, late()));
    });
    LATE.set(true);
}

/// Whether this thread's search goes on: somebody still waits for it, and it did not [`fail`].
///
/// # Errors
///
/// The error it failed with, or OpenSearch's `task_cancelled_exception` when nobody waits.
pub fn check() -> Result<(), IndexError> {
    if let Some((error, was_late)) = FAILED.take() {
        LATE.set(was_late);
        return Err(error);
    }
    if cancelled() {
        return Err(IndexError::of(
            ErrorKind::TaskCancelledException,
            "The search was cancelled: its client closed the connection",
        ));
    }
    Ok(())
}

/// Asks [`now`] once every [`Pace::STEPS`] steps of a loop too fast to read the clock at each.
#[derive(Debug, Default)]
pub struct Pace(u32);

impl Pace {
    /// As many as an aggregation collects at a time.
    pub const STEPS: u32 = 1024;

    /// Whether the loop must stop at this step: always once the search is [`late`].
    #[inline]
    pub fn late(&mut self) -> bool {
        if self.is_due() { now() } else { late() }
    }

    /// Whether a loop that reduces or shows what a search found must stop at this step ([`shown`]).
    #[inline]
    pub fn shown(&mut self) -> bool {
        self.is_due() && shown()
    }

    fn is_due(&mut self) -> bool {
        self.0 = (self.0 + 1) % Self::STEPS;
        self.0 == 0
    }
}

#[cfg(test)]
mod tests;
