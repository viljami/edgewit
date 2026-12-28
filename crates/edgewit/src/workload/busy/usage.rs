//! How busy the node is: the shares of its processors, its memory and its disk's time that it uses, each averaged over a
//! window.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use edgewit_workload::pressure::Average;
use serde_json::{Value, json};

use super::{
    Resource,
    disks::{self, Device},
    settings::{CPU_WINDOW, IO_WINDOW, LONG_WINDOW, MEMORY_WINDOW, WINDOW, window},
};
use crate::{memory, nodes_stats::system};

/// The time between two looks at the processors and the memory, as in OpenSearch.
pub(super) const INTERVAL: Duration = Duration::from_millis(500);

/// How many of those looks there are for one at the disk.
const LOOKS_PER_DISK: u32 = 10;

/// The last looks at the node.
#[derive(Debug)]
pub(super) struct Usage {
    cpu: Average,
    memory: Average,
    io: Average,
    looks: u32,
    /// The processor time of this process at the last look.
    ticks: Option<(Instant, u64)>,
    /// How long the disk had been busy at its last look, in milliseconds.
    disk: Option<(Instant, u64)>,
    /// When the last look was, in milliseconds since the epoch.
    at: u64,
}

/// How many looks fit in the window of a setting.
fn size(window: u128, every: Duration) -> usize {
    usize::try_from(window / every.as_millis())
        .unwrap_or(usize::MAX)
        .max(1)
}

impl Default for Usage {
    fn default() -> Self {
        let mut usage = Self {
            cpu: Average::default(),
            memory: Average::default(),
            io: Average::default(),
            looks: 0,
            ticks: None,
            disk: None,
            at: 0,
        };
        usage.resize(|name| {
            let window = if name == IO_WINDOW {
                LONG_WINDOW
            } else {
                WINDOW
            };
            window.to_owned()
        });
        usage
    }
}

impl Usage {
    /// A node that uses `cpu` percent of its processors and `io` percent of its disk's time.
    #[cfg(test)]
    pub(super) fn with(cpu: u64, io: u64) -> Self {
        let mut usage = Self::default();
        usage.resize(|_| "0ms".to_owned());
        usage.cpu.note(cpu);
        usage.io.note(io);
        usage
    }

    /// Gives each average the window that `value` says. One whose window changes starts over.
    pub(super) fn resize(&mut self, value: impl Fn(&str) -> String) {
        let looks = |name: &str, every| size(window(name, &value(name)), every);
        self.cpu.resize(looks(CPU_WINDOW, INTERVAL));
        self.memory.resize(looks(MEMORY_WINDOW, INTERVAL));
        self.io.resize(looks(IO_WINDOW, INTERVAL * LOOKS_PER_DISK));
    }

    /// Looks at the node once, whose data is on `device`.
    pub(super) fn look(&mut self, device: Option<Device>) {
        let now = Instant::now();
        self.at = system::now_millis();
        let ticks = system::own_ticks().map(|ticks| (now, ticks));
        if let Some((before, now)) = self.ticks.zip(ticks) {
            let used = now.1.saturating_sub(before.1);
            self.cpu.note(system::busy_percent(used, now.0 - before.0));
        }
        self.ticks = ticks;
        if let Some((used, total)) = system::own_memory().zip(memory::total()) {
            self.memory.note(system::percent(used, total));
        }
        if self.looks.is_multiple_of(LOOKS_PER_DISK) {
            let disk = device.and_then(disks::busy).map(|busy| (now, busy));
            if let Some((before, now)) = self.disk.zip(disk) {
                self.io
                    .note(share(now.1.saturating_sub(before.1), now.0 - before.0));
            }
            self.disk = disk;
        }
        self.looks = self.looks.wrapping_add(1);
    }

    /// How much of `resource` the node uses, in percent; none before its window is full.
    pub(super) fn of(&self, resource: Resource) -> Option<f64> {
        let average = match resource {
            Resource::Cpu => &self.cpu,
            Resource::Io => &self.io,
        };
        average.is_full().then(|| average.value())
    }

    /// The `resource_usage_stats` of `_nodes/stats` for the node `id`: nothing before the first windows are full.
    pub(super) fn stats(&self, id: &str) -> Value {
        let (Some(cpu), true) = (self.of(Resource::Cpu), self.memory.is_full()) else {
            return json!({});
        };
        let shown = |percent: f64| format!("{percent:.1}");
        // OpenSearch's value while it knows none.
        let io = self.of(Resource::Io).unwrap_or(-1.0);
        json!({id: {
            "timestamp": self.at,
            "cpu_utilization_percent": shown(cpu),
            "memory_utilization_percent": shown(self.memory.value()),
            "io_usage_stats": {"max_io_utilization_percent": shown(io)},
        }})
    }
}

/// The percentage of `time` that `busy` milliseconds are.
fn share(busy: u64, time: Duration) -> u64 {
    let time = u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
    system::percent(busy, time)
}

/// The device that holds `dir`.
pub(super) fn device(dir: &Path) -> Option<Device> {
    disks::holding(dir)
}

#[cfg(test)]
mod tests;
