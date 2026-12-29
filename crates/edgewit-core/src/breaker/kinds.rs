//! The circuit breakers of a node (ADR 0457): each counts the memory that one kind of work keeps, has a limit of its own,
//! and all together have one, OpenSearch's `parent`.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/circuit-breaker/>

use std::{
    fmt::Write as _,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::{
    aggs::values::{count_f64, to_i64},
    error::{ErrorKind, IndexError},
    units::bytes_text,
};

/// What the running searches keep.
pub static REQUEST: Breaker = Breaker::new("request", 1.0);
/// What was worked out of segments and is kept for the searches after.
pub static FIELDDATA: Breaker = Breaker::new("fielddata", 1.03);
/// The bodies of the requests that the node works on.
pub static IN_FLIGHT: Breaker = Breaker::new("in_flight_requests", 2.0);

/// The most bytes that all of them may count together; no limit until the node sets one.
static TOTAL: AtomicU64 = AtomicU64::new(u64::MAX);
/// How often that limit refused something.
static TOTAL_REFUSED: AtomicU64 = AtomicU64::new(0);

/// All breakers but the one of the whole.
const ALL: [&Breaker; 3] = [&REQUEST, &FIELDDATA, &IN_FLIGHT];

/// One of the breakers.
#[derive(Debug)]
pub struct Breaker {
    name: &'static str,
    limit: AtomicU64,
    /// The bits of the number that what is kept is multiplied by before it is compared.
    overhead: AtomicU64,
    used: AtomicU64,
    refused: AtomicU64,
}

/// A breaker as `_nodes/stats` shows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub name: &'static str,
    /// `None` without a limit.
    pub limit: Option<u64>,
    pub used: u64,
    pub overhead: f64,
    pub refused: u64,
}

impl Breaker {
    const fn new(name: &'static str, overhead: f64) -> Self {
        Self {
            name,
            limit: AtomicU64::new(u64::MAX),
            overhead: AtomicU64::new(overhead.to_bits()),
            used: AtomicU64::new(0),
            refused: AtomicU64::new(0),
        }
    }

    /// Sets the limit in bytes, none for `None`, and what is kept counts `overhead` times.
    pub fn set(&self, limit: Option<u64>, overhead: f64) {
        self.set_limit(limit.unwrap_or(u64::MAX));
        self.overhead.store(overhead.to_bits(), Ordering::Relaxed);
    }

    pub(super) fn set_limit(&self, bytes: u64) {
        self.limit.store(bytes, Ordering::Relaxed);
    }

    /// The most bytes that may be kept, before they are multiplied.
    #[must_use]
    pub fn room(&self) -> u64 {
        let limit = self.limit.load(Ordering::Relaxed);
        let overhead = self.overhead();
        if limit == u64::MAX || overhead <= 0.0 {
            return limit;
        }
        whole(count_f64(limit) / overhead)
    }

    #[must_use]
    pub fn stats(&self) -> Stats {
        Stats {
            name: self.name,
            limit: given(&self.limit),
            used: self.used(),
            overhead: self.overhead(),
            refused: self.refused.load(Ordering::Relaxed),
        }
    }

    pub(super) fn used(&self) -> u64 {
        self.used.load(Ordering::Relaxed)
    }

    fn overhead(&self) -> f64 {
        f64::from_bits(self.overhead.load(Ordering::Relaxed))
    }

    /// Counts `bytes` more, without a look at the limit. It returns what is kept now.
    pub(super) fn add(&self, bytes: u64) -> u64 {
        self.used
            .fetch_add(bytes, Ordering::Relaxed)
            .saturating_add(bytes)
    }

    pub(super) fn give_back(&self, bytes: u64) {
        self.used.fetch_sub(bytes, Ordering::Relaxed);
    }

    /// Whether `used` bytes here are over the limit, or take all breakers over theirs.
    pub(super) fn is_over(&self, used: u64) -> bool {
        self.weighed(used) > self.limit.load(Ordering::Relaxed)
            || sum(self.usages(used)) > TOTAL.load(Ordering::Relaxed)
    }

    /// What each breaker counts, with `used` bytes here.
    fn usages(&self, used: u64) -> [(&'static str, u64); 3] {
        ALL.map(|breaker| {
            let is_this = std::ptr::eq(breaker, self);
            let used = if is_this { used } else { breaker.used() };
            (breaker.name, breaker.weighed(used))
        })
    }

    /// The refusal of `what`, with `used` bytes here.
    pub(super) fn refuse(&self, used: u64, what: &str) -> IndexError {
        let usages = self.usages(used);
        let (used, limit) = (self.weighed(used), self.limit.load(Ordering::Relaxed));
        if used <= limit && sum(usages) > TOTAL.load(Ordering::Relaxed) {
            return refuse_together(what, usages);
        }
        self.refused.fetch_add(1, Ordering::Relaxed);
        too_large(self.name, what, (used, limit), self.is_permanent(), "")
    }

    /// Counts `bytes` that `what` keeps, until the answer is dropped.
    ///
    /// # Errors
    ///
    /// OpenSearch's `circuit_breaking_exception` past a limit. Nothing is counted then.
    pub fn hold(&'static self, bytes: u64, what: &str) -> Result<Held, IndexError> {
        let mut held = self.count(0);
        held.grow(bytes, what)?;
        Ok(held)
    }

    /// Counts `bytes` until the answer is dropped, also past a limit.
    pub fn count(&'static self, bytes: u64) -> Held {
        self.add(bytes);
        Held { bytes, by: self }
    }

    /// `used` bytes as they are compared with the limit.
    fn weighed(&self, used: u64) -> u64 {
        whole(count_f64(used) * self.overhead())
    }

    /// Whether what it counts stays when the requests of now have ended.
    fn is_permanent(&self) -> bool {
        self.name == FIELDDATA.name
    }
}

/// Bytes that count against a limit until this is dropped, on whatever thread.
#[derive(Debug)]
pub struct Held {
    pub(super) bytes: u64,
    pub(super) by: &'static Breaker,
}

impl Held {
    /// Counts `bytes` more for `what`. A limit of 0 refuses everything, also what keeps nothing.
    ///
    /// # Errors
    ///
    /// OpenSearch's `circuit_breaking_exception` past a limit. They are not counted then.
    pub fn grow(&mut self, bytes: u64, what: &str) -> Result<(), IndexError> {
        let by = self.by;
        let mut before = by.used();
        // What is refused is never counted, not even for a moment: others would be refused with it.
        loop {
            let after = before.saturating_add(bytes);
            if by.limit.load(Ordering::Relaxed) == 0 || by.is_over(after) {
                return Err(by.refuse(after, what));
            }
            let counted =
                by.used
                    .compare_exchange_weak(before, after, Ordering::Relaxed, Ordering::Relaxed);
            match counted {
                Ok(_) => break,
                Err(now) => before = now,
            }
        }
        self.bytes += bytes;
        Ok(())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.by.give_back(self.bytes);
    }
}

/// Sets the most bytes that all breakers may count together; none for `None`.
pub fn set_total(limit: Option<u64>) {
    TOTAL.store(limit.unwrap_or(u64::MAX), Ordering::Relaxed);
}

/// Every breaker, and the one of the whole.
#[must_use]
pub fn stats() -> [Stats; 4] {
    let whole = Stats {
        name: "parent",
        limit: given(&TOTAL),
        used: together(),
        overhead: 1.0,
        refused: TOTAL_REFUSED.load(Ordering::Relaxed),
    };
    [REQUEST.stats(), FIELDDATA.stats(), IN_FLIGHT.stats(), whole]
}

fn given(limit: &AtomicU64) -> Option<u64> {
    let limit = limit.load(Ordering::Relaxed);
    (limit != u64::MAX).then_some(limit)
}

/// What all breakers count.
fn together() -> u64 {
    sum(ALL.map(|breaker| (breaker.name, breaker.weighed(breaker.used()))))
}

fn sum(usages: [(&str, u64); 3]) -> u64 {
    usages
        .into_iter()
        .fold(0, |sum, (_, used)| sum.saturating_add(used))
}

fn refuse_together(what: &str, by: [(&str, u64); 3]) -> IndexError {
    TOTAL_REFUSED.fetch_add(1, Ordering::Relaxed);
    let mut usages = ", usages [".to_owned();
    for (place, (name, used)) in by.into_iter().enumerate() {
        let comma = if place == 0 { "" } else { ", " };
        let _ = write!(usages, "{comma}{name}={used}/{}", bytes_text(used));
    }
    usages.push(']');
    let used = sum(by);
    let is_permanent = FIELDDATA.weighed(FIELDDATA.used()) > used / 2;
    let limit = TOTAL.load(Ordering::Relaxed);
    too_large("parent", what, (used, limit), is_permanent, &usages)
}

fn too_large(
    name: &str,
    what: &str,
    (used, limit): (u64, u64),
    is_permanent: bool,
    rest: &str,
) -> IndexError {
    let reason = format!(
        "[{name}] Data too large, data for [{what}] would be [{used}/{}], which is larger than the limit of \
         [{limit}/{}]{rest}",
        bytes_text(used),
        bytes_text(limit)
    );
    let durability = if is_permanent {
        "PERMANENT"
    } else {
        "TRANSIENT"
    };
    IndexError::of(ErrorKind::CircuitBreakingException, reason)
        .with_metadata("bytes_wanted", used.to_string())
        .with_metadata("bytes_limit", limit.to_string())
        .with_metadata("durability", durability)
}

fn whole(bytes: f64) -> u64 {
    u64::try_from(to_i64(bytes)).unwrap_or(0)
}

#[cfg(test)]
mod tests;
