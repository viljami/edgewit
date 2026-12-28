//! The cluster settings of admission control.

use edgewit_core::units;

use super::{Resource, Work};
use crate::workload::pressure::settings::Mode;

/// Whether a busy node refuses work, only counts what it would refuse, or neither.
pub const MODE: &str = "admission_control.transport.mode";
/// The mode for one resource, where it is another one.
pub const CPU_MODE: &str = "admission_control.transport.cpu_usage.mode_override";
pub const IO_MODE: &str = "admission_control.transport.io_usage.mode_override";
/// From which percentage of the processors, or of the time that a disk is busy, work is refused.
pub const SEARCH_CPU: &str = "admission_control.search.cpu_usage.limit";
pub const SEARCH_IO: &str = "admission_control.search.io_usage.limit";
pub const INDEXING_CPU: &str = "admission_control.indexing.cpu_usage.limit";
pub const INDEXING_IO: &str = "admission_control.indexing.io_usage.limit";
/// Over which time each use is averaged.
pub const CPU_WINDOW: &str = "node.resource.tracker.global_cpu_usage.window_duration";
pub const IO_WINDOW: &str = "node.resource.tracker.global_io_usage.window_duration";
pub const MEMORY_WINDOW: &str = "node.resource.tracker.global_jvmmp.window_duration";
/// OpenSearch's windows for the processors and the memory, and for the disk.
pub(crate) const WINDOW: &str = "30s";
pub(crate) const LONG_WINDOW: &str = "120s";

/// OpenSearch's name of the modes, for its error.
pub(crate) const MODES: &str = "AdmissionControlMode";

/// OpenSearch's limit, in percent.
const LIMIT: i64 = 95;

/// When a node refuses work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rules {
    modes: [Mode; 2],
    /// The limit of each resource for each kind of work.
    limits: [[i64; 2]; 2],
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            modes: [Mode::Disabled; 2],
            limits: [[LIMIT; 2]; 2],
        }
    }
}

impl Rules {
    /// The rules that `value` gives, a setting that is not set having none.
    pub(super) fn read(value: impl Fn(&str) -> Option<String>) -> Self {
        let mode = |name| Mode::named(&value(name)?);
        let node = mode(MODE).unwrap_or(Mode::Disabled);
        let limit = |name| {
            let set = value(name).and_then(|text| text.parse().ok());
            set.unwrap_or(LIMIT)
        };
        Self {
            modes: [CPU_MODE, IO_MODE].map(|name| mode(name).unwrap_or(node)),
            limits: [
                [SEARCH_CPU, INDEXING_CPU].map(limit),
                [SEARCH_IO, INDEXING_IO].map(limit),
            ],
        }
    }

    pub(super) const fn mode(&self, resource: Resource) -> Mode {
        self.modes[resource as usize]
    }

    pub(super) const fn limit(&self, resource: Resource, work: Work) -> i64 {
        self.limits[resource as usize][work as usize]
    }

    /// Whether any use is looked at.
    pub(super) fn is_on(&self) -> bool {
        self.modes.iter().any(|mode| *mode != Mode::Disabled)
    }
}

/// The time that `text`, the value of the window `name`, says in milliseconds.
pub(super) fn window(name: &str, text: &str) -> u128 {
    let time = units::time_value(name, text).ok().flatten();
    time.map_or(0, |time| time.as_millis())
}
