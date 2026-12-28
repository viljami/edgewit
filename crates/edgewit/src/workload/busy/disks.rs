//! How long the disk that holds the node's data has been busy, from Linux's `/proc/diskstats`.

use std::{fs, path::Path};

/// A disk or a part of one, by its major and minor number.
pub(super) type Device = (u64, u64);

/// The device that holds `dir`; none on a system that has no such numbers.
#[cfg(unix)]
pub(super) fn holding(dir: &Path) -> Option<Device> {
    use std::os::unix::fs::MetadataExt;

    fs::metadata(dir).ok().map(|dir| numbers(dir.dev()))
}

#[cfg(not(unix))]
pub(super) fn holding(_dir: &Path) -> Option<Device> {
    None
}

/// The major and the minor number in a device number of Linux.
fn numbers(device: u64) -> Device {
    (
        (device >> 8) & 0xfff | (device >> 32) & !0xfff,
        device & 0xff | (device >> 12) & 0xffff_ff00,
    )
}

/// The milliseconds that `device` has been busy since the machine started. None for one that the machine does not count,
/// such as the layers of a container or a file system in memory.
pub(super) fn busy(device: Device) -> Option<u64> {
    busy_in(&fs::read_to_string("/proc/diskstats").ok()?, device)
}

fn busy_in(text: &str, (major, minor): Device) -> Option<u64> {
    text.lines().find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let number = |at: usize| fields.get(at)?.parse::<u64>().ok();
        let is_it = number(0) == Some(major) && number(1) == Some(minor);
        is_it.then(|| number(12)).flatten()
    })
}

#[cfg(test)]
mod tests;
