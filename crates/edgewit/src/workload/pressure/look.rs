//! One look at the node: whether it is short of processors or memory, and which searches go.

use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use edgewit_core::{aggs::values::count_f64, breaker};
use edgewit_workload::{limits::Resource, pressure::Load};

use super::{
    super::{jobs, settings::Mode as Management},
    Pressure,
    settings::{self, Mode},
    whole,
};
use crate::{insights::cost::nanos, node::Node, nodes_stats::system, workload::state::lock};

/// A whole search or a part of one that runs.
pub(super) enum Task {
    Whole(Arc<whole::Task>),
    Part(Arc<jobs::Job>),
}

impl Task {
    fn cancel(&self, reason: String) -> bool {
        match self {
            Self::Whole(task) => task.halt.cancel(reason),
            Self::Part(job) => job.cancel(reason),
        }
    }

    /// Notes that the log names it. Whether that is new.
    fn name(&self) -> bool {
        let is_named = match self {
            Self::Whole(task) => &task.is_named,
            Self::Part(job) => &job.is_named,
        };
        !is_named.swap(true, Ordering::Relaxed)
    }
}

/// The tasks that run on `node` with what they used, longest first: the whole searches or the parts. A whole search used what
/// its parts on this node did. The searches of a workload group are left to it.
pub(super) fn running(node: &Node, pressure: &Pressure, is_whole: bool) -> Vec<(Task, Load)> {
    let kept = node.workload.kept();
    let is_managed = Management::of(&node.settings) == Management::Enabled;
    let is_ours = |group: &str| !is_managed || kept.groups.get(group).is_none();
    let parts: Vec<Arc<jobs::Job>> = lock(&node.workload.jobs)
        .running
        .values()
        .cloned()
        .collect();
    let mut tasks: Vec<(Task, Load)> = if is_whole {
        let whole = pressure
            .running
            .values()
            .filter(|task| is_ours(&task.group));
        let with_load = whole.map(|task| {
            let own = parts
                .iter()
                .filter(|part| part.parent.as_ref() == Some(&task.id));
            let (cpu, bytes) = own.fold(task.costs.of(&node.id), |(cpu, bytes), part| {
                (cpu + nanos(&part.meter), bytes + part.meter.bytes())
            });
            let load = Load {
                cpu: Duration::from_nanos(cpu),
                bytes,
                elapsed: task.since.elapsed(),
            };
            (Task::Whole(Arc::clone(task)), load)
        });
        with_load.collect()
    } else {
        // A search that was stopped takes its parts along.
        let gone: Vec<&String> = pressure
            .running
            .values()
            .filter(|task| task.halt.reason().is_some())
            .map(|task| &task.id)
            .collect();
        let ours = parts.into_iter().filter(|part| {
            is_ours(&part.group) && !part.parent.as_ref().is_some_and(|id| gone.contains(&id))
        });
        let with_load = ours.map(|part| {
            let load = Load {
                cpu: part.meter.cpu(),
                bytes: part.meter.bytes(),
                elapsed: part.since.elapsed(),
            };
            (Task::Part(part), load)
        });
        with_load.collect()
    };
    tasks.sort_by_key(|(_, load)| std::cmp::Reverse(load.elapsed));
    tasks
}

/// Whether `node` has been short of processors and of memory for long enough.
fn shortage(node: &Node, pressure: &mut Pressure, memory: f64) -> (bool, bool) {
    let now = system::own_ticks().map(|ticks| (Instant::now(), ticks));
    let busy = pressure.ticks.zip(now).map_or(0, |(before, now)| {
        system::busy_percent(now.1.saturating_sub(before.1), now.0 - before.0)
    });
    pressure.ticks = now;
    let (_, used, _) = breaker::stats();
    let needed = node.settings.value(settings::BREACHES).parse().unwrap_or(3);
    let is_reached = |share: f64, name| share >= settings::number(&node.settings, name);
    let (cpu, heap) = &mut pressure.streaks;
    (
        cpu.note(is_reached(count_f64(busy) / 100.0, settings::CPU), needed),
        heap.note(
            is_reached(count_f64(used) / memory, settings::MEMORY),
            needed,
        ),
    )
}

/// Looks at `node` once and names or stops searches when it is short of something. Whether any search runs.
pub(super) fn look(node: &Node) -> bool {
    let mut pressure = lock(&node.workload.pressure);
    if pressure.running.is_empty() && lock(&node.workload.jobs).running.is_empty() {
        pressure.is_watched = false;
        pressure.streaks = Default::default();
        return false;
    }
    let mode = Mode::of(&node.settings);
    if mode == Mode::Disabled {
        return true;
    }
    let memory = jobs::whole(Resource::Memory);
    let short = shortage(node, &mut pressure, memory);
    if short != (false, false) {
        for is_whole in [true, false] {
            relieve(node, &mut pressure, is_whole, (mode, short, memory));
        }
    }
    true
}

/// The time in milliseconds.
fn now() -> f64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    since.as_secs_f64() * 1000.0
}

/// Names the whole searches, or the parts, that use too much, and stops them in the mode for it, up to the limits.
fn relieve(
    node: &Node,
    pressure: &mut Pressure,
    is_whole: bool,
    (mode, short, memory): (Mode, (bool, bool), f64),
) {
    let tasks = running(node, pressure, is_whole);
    let (side, names) = pressure.side(is_whole);
    let all = tasks.iter().map(|(_, load)| count_f64(load.bytes));
    let all = all.fold(0.0, |sum, bytes| sum + bytes);
    if all < (settings::number(&node.settings, names.all) * memory).floor() {
        return;
    }
    let limits = names.limits(&node.settings, memory);
    let (ratio, rate, burst) = names.pace(&node.settings);
    side.average.resize(names.window(&node.settings));
    let average = side.average.is_full().then(|| side.average.value());
    for (task, load) in tasks {
        let reasons = limits.reasons(&load, short, average);
        if reasons.is_empty() {
            continue;
        }
        let texts: Vec<String> = reasons.iter().map(ToString::to_string).collect();
        let text = texts.join(", ");
        if task.name() {
            let what = if is_whole {
                "search"
            } else {
                "part of a search"
            };
            tracing::warn!("[{} mode] a {what} uses too much: {text}", mode.name());
        }
        if mode != Mode::Enforced {
            continue;
        }
        let has_time = side.by_time.take(now(), rate, burst);
        let has_done = side.by_done.take(count_f64(side.completed), ratio, burst);
        if !has_time && !has_done {
            side.limited += 1;
            return;
        }
        if task.cancel(text) {
            side.note(&reasons);
        }
    }
}
