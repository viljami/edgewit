//! The deterministic synthetic dataset (spec §8a): document `n` is always the same, with keyword, numeric and date
//! fields.

use std::{fmt::Write, ops::Range};

use serde_json::json;

/// 2026-01-01T00:00:00Z in seconds since the epoch.
const START: u64 = 1_767_225_600;
const HOSTS: u64 = 50;
const SERVICES: [&str; 5] = ["api", "auth", "billing", "search", "worker"];
const LEVELS: [&str; 4] = ["debug", "info", "warn", "error"];
const STATUSES: [u16; 6] = [200, 200, 200, 201, 404, 500];

/// The `PUT /bench` body: the fixed mapping.
pub fn index() -> String {
    json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {"properties": {
            "host": {"type": "keyword"},
            "service": {"type": "keyword"},
            "level": {"type": "keyword"},
            "status": {"type": "integer"},
            "latency_ms": {"type": "double"},
            "bytes": {"type": "long"},
            "@timestamp": {"type": "date"},
        }},
    })
    .to_string()
}

/// Document `n`'s source.
pub fn document(n: u64) -> String {
    // A fixed multiplicative hash, so values look scattered but never change between runs.
    let h = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
    let pick = |len: usize| usize::try_from(h % len as u64).unwrap_or(0);
    let seconds = START + n;
    json!({
        "host": format!("host-{:02}", h % HOSTS),
        "service": SERVICES[pick(SERVICES.len())],
        "level": LEVELS[pick(LEVELS.len())],
        "status": STATUSES[pick(STATUSES.len())],
        "latency_ms": f64::from(u32::try_from(h % 100_000).unwrap_or(0)) / 100.0,
        "bytes": h % 1_000_000,
        "@timestamp": seconds * 1000,
    })
    .to_string()
}

/// The `_bulk` body that indexes documents `range` with ids `0..`.
pub fn bulk(range: Range<u64>) -> String {
    let mut body = String::new();
    for n in range {
        let _ = writeln!(body, "{{\"index\":{{\"_id\":\"{n}\"}}}}\n{}", document(n));
    }
    body
}

#[cfg(test)]
mod tests;
