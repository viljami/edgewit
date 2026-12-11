//! Resident memory from the container's own cgroup (spec §8a): anonymous memory plus mapped file pages, which is
//! what the process holds resident. Page cache the kernel may drop at will is left out.

use std::error::Error;

/// The container's `memory.stat`: cgroup v2 first, then v1.
pub const READ_STAT: &str =
    "cat /sys/fs/cgroup/memory.stat 2>/dev/null || cat /sys/fs/cgroup/memory/memory.stat";

/// RSS in bytes from `memory.stat`: `anon + file_mapped` (v2) or `total_rss + total_mapped_file` (v1).
pub fn rss(stat: &str) -> Result<u64, Box<dyn Error>> {
    let value = |name: &str| {
        stat.lines()
            .filter_map(|line| line.split_once(' '))
            .find(|(key, _)| *key == name)
            .and_then(|(_, value)| value.trim().parse::<u64>().ok())
    };
    if let (Some(anon), Some(mapped)) = (value("anon"), value("file_mapped")) {
        return Ok(anon + mapped);
    }
    if let (Some(rss), Some(mapped)) = (value("total_rss"), value("total_mapped_file")) {
        return Ok(rss + mapped);
    }
    Err(format!("no RSS fields in memory.stat: {stat:.300}").into())
}

#[cfg(test)]
mod tests;
