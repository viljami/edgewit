//! `_nodes/stats/search_backpressure`: what runs now, and what was stopped since the node started.

use std::time::Duration;

use edgewit_workload::pressure::Load;
use serde_json::{Value, json};

use super::{Pressure, look::running, settings::Mode};
use crate::{node::Node, workload::state::lock};

/// The section of `node`.
pub(crate) fn stats(node: &Node) -> Value {
    let mut pressure = lock(&node.workload.pressure);
    json!({
        "search_task": side(node, &mut pressure, true),
        "search_shard_task": side(node, &mut pressure, false),
        "mode": Mode::of(&node.settings).name(),
    })
}

/// The largest of `numbers` and their average.
fn most(numbers: impl Iterator<Item = u128> + Clone) -> (u128, u128) {
    let count = numbers.clone().count() as u128;
    let most = numbers.clone().max().unwrap_or_default();
    (most, numbers.sum::<u128>() / count.max(1))
}

fn side(node: &Node, pressure: &mut Pressure, is_whole: bool) -> Value {
    let running = running(node, pressure, is_whole);
    let (side, _) = pressure.side(is_whole);
    let times = |time: fn(&Load) -> Duration, stopped: u64| {
        let (most, average) = most(running.iter().map(|(_, load)| time(load).as_millis()));
        json!({
            "cancellation_count": stopped,
            "current_max_millis": most,
            "current_avg_millis": average,
        })
    };
    let (most, average) = most(running.iter().map(|(_, load)| u128::from(load.bytes)));
    json!({
        "resource_tracker_stats": {
            "cpu_usage_tracker": times(|load| load.cpu, side.cpu),
            "heap_usage_tracker": {
                "cancellation_count": side.heap,
                "current_max_bytes": most,
                "current_avg_bytes": average,
                "rolling_avg_bytes": side.average.whole(),
            },
            "elapsed_time_tracker": times(|load| load.elapsed, side.elapsed),
        },
        "completion_count": side.completed,
        "cancellation_stats": {
            "cancellation_count": side.cancelled,
            "cancellation_limit_reached_count": side.limited,
        },
    })
}
