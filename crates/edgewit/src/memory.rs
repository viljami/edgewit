//! How much memory this node may use: the machine's, or less when a container or a service unit limits it. Read from
//! Linux's `/proc` and `/sys` without unsafe code.

use std::{fs, path::Path};

use edgewit_core::units;

use crate::nodes_stats::system;

/// The limits of a process (`setrlimit`, `LimitDATA=` of a service unit, `ulimit`) past which it gets no more memory.
const PROCESS: [&str; 2] = ["Max data size", "Max address space"];

/// The memory this node may use, in bytes; `None` on a system without `/proc`.
#[must_use]
pub fn total() -> Option<u64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let ((machine, _), _) = system::meminfo(&text)?;
    let group = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let process = fs::read_to_string("/proc/self/limits").unwrap_or_default();
    let limits = [
        group_limit(Path::new("/sys/fs/cgroup"), &group),
        process_limit(&process),
    ];
    Some(limits.into_iter().flatten().fold(machine, u64::min))
}

/// Half the lowest limit of the memory of this process: `limits` is `/proc/self/limits`'s text. Such a limit also counts what
/// the allocator has taken for later, or keeps free between what is in use.
fn process_limit(limits: &str) -> Option<u64> {
    let limits = limits.lines().filter_map(|line| {
        let mut names = PROCESS.iter();
        let numbers = names.find_map(|name| line.strip_prefix(name))?;
        numbers.split_whitespace().next()?.parse().ok()
    });
    limits.min().map(|limit: u64| limit / 2)
}

/// The lowest memory limit of this process's control group and the ones around it: `groups` is `/proc/self/cgroup`'s
/// text and `root` where the groups are mounted. Version 1 keeps memory in a tree of its own.
fn group_limit(root: &Path, groups: &str) -> Option<u64> {
    let limits = groups.lines().filter_map(|line| {
        let mut parts = line.splitn(3, ':').skip(1);
        let (controllers, path) = (parts.next()?, parts.next()?);
        let (tree, file) = if controllers.is_empty() {
            (root.to_owned(), "memory.max")
        } else if controllers.split(',').any(|name| name == "memory") {
            (root.join("memory"), "memory.limit_in_bytes")
        } else {
            return None;
        };
        Path::new(path.trim_start_matches('/'))
            .ancestors()
            .filter_map(|group| {
                let text = fs::read_to_string(tree.join(group).join(file)).ok()?;
                text.trim().parse::<u64>().ok()
            })
            .min()
    });
    limits.min()
}

/// `text`, a percentage of `total` or a byte size, in bytes.
#[must_use]
pub fn share(text: &str, total: u64) -> Option<u64> {
    let Some(percent) = text.trim().strip_suffix('%') else {
        return units::bytes(text);
    };
    let percent: f64 = percent.trim().parse().ok()?;
    if !(0.0..=100.0).contains(&percent) {
        return None;
    }
    // In thousandths of a percent, so no float has to hold the bytes.
    let parts: u128 = format!("{:.0}", percent * 1000.0).parse().ok()?;
    u64::try_from(u128::from(total) * parts / 100_000).ok()
}

#[cfg(test)]
mod tests;
