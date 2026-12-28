//! What a search cost on each node: the nodes that do a part of it say so in a header of their answer.

use std::sync::{Arc, Mutex, PoisonError};

use axum::http::{HeaderMap, HeaderName, HeaderValue};
use edgewit_core::meter::Meter;
use serde::{Deserialize, Serialize};

/// The header: the number of the part on its node, the nanoseconds of the processor and the bytes.
const HEADER: HeaderName = HeaderName::from_static("x-edgewit-cost");

/// What one part of a search cost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Usage {
    pub node: String,
    pub number: u64,
    pub nanos: u64,
    pub bytes: u64,
}

/// The nanoseconds of the processor that `meter` counted so far.
pub(crate) fn nanos(meter: &Meter) -> u64 {
    u64::try_from(meter.cpu().as_nanos()).unwrap_or(u64::MAX)
}

/// What the parts of a search cost so far.
#[derive(Debug, Clone, Default)]
pub(crate) struct Costs(Arc<Mutex<Vec<Usage>>>);

impl Costs {
    pub(crate) fn add(&self, usage: Usage) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(usage);
    }

    pub(crate) fn take(&self) -> Vec<Usage> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The nanoseconds of the processor and the bytes of the parts that `node` did, which stay noted.
    pub(crate) fn of(&self, node: &str) -> (u64, u64) {
        let parts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let own = parts.iter().filter(|part| part.node == node);
        own.fold((0, 0), |(nanos, bytes), part| {
            (nanos + part.nanos, bytes + part.bytes)
        })
    }

    /// Says in `headers` what the parts cost.
    pub(crate) fn write(&self, headers: &mut HeaderMap) {
        for usage in self.take() {
            let text = format!("{},{},{}", usage.number, usage.nanos, usage.bytes);
            if let Ok(value) = HeaderValue::from_str(&text) {
                headers.append(HEADER, value);
            }
        }
    }

    /// Adds what `node` says in the `headers` of its answer. A node of an older release says nothing.
    pub(crate) fn read(&self, node: &str, headers: &HeaderMap) {
        for value in headers.get_all(HEADER) {
            let text = value.to_str().unwrap_or_default();
            let numbers: Vec<u64> = text
                .split(',')
                .filter_map(|part| part.parse().ok())
                .collect();
            if let [number, nanos, bytes] = numbers[..] {
                let node = node.to_owned();
                self.add(Usage {
                    node,
                    number,
                    nanos,
                    bytes,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests;
