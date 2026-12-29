//! The settings of the circuit breakers (ADR 0103, 0457), and what `_nodes/stats/breaker` shows of them.

use edgewit_core::{
    breaker::kinds::{self, Breaker},
    units::bytes_text,
};
use serde_json::{Map, Value, json};

use crate::memory;

/// The names of a breaker's settings.
#[derive(Debug)]
pub(crate) struct Names {
    pub limit: &'static str,
    pub overhead: &'static str,
}

/// What the running searches keep.
pub(crate) const REQUEST: Names = Names {
    limit: "indices.breaker.request.limit",
    overhead: "indices.breaker.request.overhead",
};
/// What is kept of segments for the searches after.
pub(crate) const FIELDDATA: Names = Names {
    limit: "indices.breaker.fielddata.limit",
    overhead: "indices.breaker.fielddata.overhead",
};
/// The bodies of requests.
pub(crate) const IN_FLIGHT: Names = Names {
    limit: "network.breaker.inflight_requests.limit",
    overhead: "network.breaker.inflight_requests.overhead",
};
/// The limit of all together.
pub(crate) const TOTAL: &str = "indices.breaker.total.limit";

/// Puts the limits in effect, each setting read with `value`.
pub(crate) fn set(value: impl Fn(&str) -> String) {
    let total = memory::total();
    let limit = |name: &str| bytes(&value(name), total);
    let set = |breaker: &Breaker, names: &Names| {
        let overhead = value(names.overhead).trim().parse().unwrap_or(1.0);
        breaker.set(limit(names.limit), overhead);
    };
    set(&kinds::REQUEST, &REQUEST);
    set(&kinds::FIELDDATA, &FIELDDATA);
    set(&kinds::IN_FLIGHT, &IN_FLIGHT);
    kinds::set_total(limit(TOTAL));
}

/// A limit in bytes, of a node with `total` bytes of memory. There is none for `-1`, nor for a part of a memory that
/// cannot be read.
fn bytes(limit: &str, total: Option<u64>) -> Option<u64> {
    match limit.trim() {
        "-1" => None,
        "0" => Some(0),
        part if part.ends_with('%') => memory::share(part, total?),
        size => memory::share(size, 0),
    }
}

/// Refuses a `limit` that is no size and no percentage.
///
/// # Errors
///
/// What OpenSearch says.
pub(crate) fn check(name: &str, limit: &str) -> Result<(), String> {
    if limit.trim() == "-1" || bytes(limit, Some(0)).is_some() {
        return Ok(());
    }
    let percentage = limit.trim().strip_suffix('%');
    if let Some(number) = percentage.filter(|number| number.parse::<f64>().is_ok()) {
        return Err(format!("percentage should be in [0-100], got [{number}]"));
    }
    Err(format!(
        "failed to parse setting [{name}] with value [{limit}] as a size in bytes: unit is missing or unrecognized"
    ))
}

/// The breakers as `_nodes/stats` shows them.
pub(crate) fn shown() -> Value {
    let shown = kinds::stats().map(|breaker| {
        let limit = breaker.limit.map_or(json!(-1), Value::from);
        let text = breaker.limit.map_or("-1b".to_owned(), bytes_text);
        let shown = json!({
            "limit_size_in_bytes": limit,
            "limit_size": text,
            "estimated_size_in_bytes": breaker.used,
            "estimated_size": bytes_text(breaker.used),
            "overhead": breaker.overhead,
            "tripped": breaker.refused,
        });
        (breaker.name.to_owned(), shown)
    });
    Value::Object(Map::from_iter(shown))
}

#[cfg(test)]
mod tests;
