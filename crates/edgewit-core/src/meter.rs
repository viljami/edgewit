//! What a search costs its thread (ADR 0410): the processor time, and the memory that it asked for. A search runs on one
//! thread, which notes both on its way ([`note`]), so that others see them while it runs.

use std::{
    cell::{Cell, RefCell},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use rustix::time::{ClockId, clock_gettime};

/// What one search has cost so far.
#[derive(Debug, Default)]
pub struct Meter {
    nanos: AtomicU64,
    bytes: AtomicU64,
}

impl Meter {
    /// The processor time.
    #[must_use]
    pub fn cpu(&self) -> Duration {
        Duration::from_nanos(self.nanos.load(Ordering::Relaxed))
    }

    /// All the memory that it asked for, also what it gave back since.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }
}

/// How long a search runs before it asks for its processor time again. The kernel takes longer to answer than a search
/// needs for a hundred documents.
const EVERY: Duration = Duration::from_millis(1);

/// The meter of a thread's search, and the processor time of the thread when it started.
struct Running {
    meter: Arc<Meter>,
    since: Duration,
    /// When it last asked for its processor time.
    asked: Cell<Instant>,
}

impl Running {
    /// Notes the time until now.
    fn time(&self) {
        let nanos = spent().saturating_sub(self.since).as_nanos();
        let nanos = u64::try_from(nanos).unwrap_or(u64::MAX);
        self.meter.nanos.store(nanos, Ordering::Relaxed);
        self.asked.set(Instant::now());
    }
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
}

/// The processor time of this thread.
fn spent() -> Duration {
    let time = clock_gettime(ClockId::ThreadCPUTime);
    Duration::try_from(time).unwrap_or_default()
}

/// Puts the meter back that a thread had before, also when its search panics.
struct Before(Option<Running>);

impl Drop for Before {
    fn drop(&mut self) {
        if let Some(running) = RUNNING.replace(self.0.take()) {
            running.time();
        }
    }
}

/// Runs `search`, whose cost `meter` shows.
pub fn measured<T>(meter: Arc<Meter>, search: impl FnOnce() -> T) -> T {
    let running = Running {
        meter,
        since: spent(),
        asked: Cell::new(Instant::now()),
    };
    let _before = Before(RUNNING.replace(Some(running)));
    search()
}

/// The processor time in nanoseconds and the bytes that this thread's search has cost so far.
#[must_use]
pub fn so_far() -> (u64, u64) {
    RUNNING.with_borrow(|running| {
        running.as_ref().map_or((0, 0), |running| {
            running.time();
            let meter = &running.meter;
            (meter.nanos.load(Ordering::Relaxed), meter.bytes())
        })
    })
}

/// Notes `bytes` more on the meter of this thread's search, if it has one, and the time until now when that was a while
/// ago.
pub(crate) fn note(bytes: u64) {
    RUNNING.with_borrow(|running| {
        if let Some(running) = running {
            running.meter.bytes.fetch_add(bytes, Ordering::Relaxed);
            if running.asked.get().elapsed() >= EVERY {
                running.time();
            }
        }
    });
}

#[cfg(test)]
mod tests;
