//! What a search costs its thread (ADR 0410): the processor time, and the memory that it asked for. A search runs on one
//! thread, which notes both on its way ([`note`]), so that others see them while it runs.

use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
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

/// The meter of a thread's search, and the processor time of the thread when it started.
struct Running {
    meter: Arc<Meter>,
    since: Duration,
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
        note(0);
        RUNNING.set(self.0.take());
    }
}

/// Runs `search`, whose cost `meter` shows.
pub fn measured<T>(meter: Arc<Meter>, search: impl FnOnce() -> T) -> T {
    let running = Running {
        meter,
        since: spent(),
    };
    let _before = Before(RUNNING.replace(Some(running)));
    search()
}

/// The processor time in nanoseconds and the bytes that this thread's search has cost so far.
#[must_use]
pub fn so_far() -> (u64, u64) {
    note(0);
    RUNNING.with_borrow(|running| {
        running.as_ref().map_or((0, 0), |Running { meter, .. }| {
            (meter.nanos.load(Ordering::Relaxed), meter.bytes())
        })
    })
}

/// Notes the time until now and `bytes` more on the meter of this thread's search, if it has one.
pub(crate) fn note(bytes: u64) {
    RUNNING.with_borrow(|running| {
        if let Some(Running { meter, since }) = running {
            let nanos = spent().saturating_sub(*since).as_nanos();
            let nanos = u64::try_from(nanos).unwrap_or(u64::MAX);
            meter.nanos.store(nanos, Ordering::Relaxed);
            meter.bytes.fetch_add(bytes, Ordering::Relaxed);
        }
    });
}

#[cfg(test)]
mod tests;
