//! A search that takes a debug build far longer than ten seconds, and the CPU time of a process.

use std::fmt::Write as _;

use serde_json::{Map, Value, json};

/// How many documents [`documents`] writes.
pub const DOCS: usize = 90_000;

/// The `_bulk` body of [`DOCS`] documents with `n` = their number.
pub fn documents() -> String {
    (0..DOCS).fold(String::new(), |mut lines, n| {
        writeln!(lines, "{{\"index\":{{}}}}\n{{\"n\":{n}}}").expect("write to a string");
        lines
    })
}

/// The slow search: 500 `percentiles` over every document, with `extra` keys.
pub fn search(extra: &Value) -> String {
    let aggs: Map<String, Value> = (0..500)
        .map(|n| (format!("p{n}"), json!({"percentiles": {"field": "n"}})))
        .collect();
    let mut body = json!({"size": 0, "aggs": aggs});
    for (key, value) in extra.as_object().expect("an object") {
        body[key] = value.clone();
    }
    body.to_string()
}

/// The CPU time process `pid` has used, in clock ticks (100 a second).
pub fn cpu_ticks(pid: u32) -> u64 {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("read its stat");
    // The fields after the command, which may hold spaces: the 12th and 13th are user and system time.
    let after = stat.rsplit(')').next().unwrap_or_default();
    after
        .split_whitespace()
        .skip(11)
        .take(2)
        .map(|ticks| ticks.parse::<u64>().expect("a number of ticks"))
        .sum()
}
