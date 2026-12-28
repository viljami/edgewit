//! What `_nodes/stats` reports about the machine and the process, read from Linux's `/proc` without unsafe code. On a
//! system without `/proc` the parts that cannot be read are left out of the answer.

use std::{
    fs,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

/// Clock ticks per second of `/proc`'s CPU times: `USER_HZ`, 100 on every Linux architecture Edgewit ships for.
const TICKS_PER_SECOND: u64 = 100;

/// The CPU times at the previous `_nodes/stats`, so a percentage covers the time since then, as OpenSearch's recent
/// load does.
struct Sample {
    at: Instant,
    busy: u64,
    total: u64,
    process: u64,
}

static LAST: Mutex<Option<Sample>> = Mutex::new(None);

/// Milliseconds since the epoch, as OpenSearch's `timestamp` fields.
#[must_use]
pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Memory in OpenSearch's shape from `/proc/meminfo`'s text: `(total, free)` and `(swap total, swap free)` in bytes.
#[must_use]
pub fn meminfo(text: &str) -> Option<((u64, u64), (u64, u64))> {
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
            .map(|kib| kib * 1024)
    };
    Some((
        (field("MemTotal")?, field("MemFree")?),
        (
            field("SwapTotal").unwrap_or(0),
            field("SwapFree").unwrap_or(0),
        ),
    ))
}

/// The 1, 5 and 15 minute load averages from `/proc/loadavg`'s text.
#[must_use]
pub fn load_average(text: &str) -> Option<[f64; 3]> {
    let mut fields = text.split_whitespace().map(str::parse::<f64>);
    Some([
        fields.next()?.ok()?,
        fields.next()?.ok()?,
        fields.next()?.ok()?,
    ])
}

/// The machine's busy and total CPU ticks from `/proc/stat`'s first line; idle and I/O wait are not busy.
#[must_use]
pub fn cpu_ticks(text: &str) -> Option<(u64, u64)> {
    let line = text.lines().find(|line| line.starts_with("cpu "))?;
    let ticks: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|tick| tick.parse().ok())
        .collect();
    let total: u64 = ticks.iter().sum();
    let idle = ticks.get(3)? + ticks.get(4).unwrap_or(&0);
    Some((total - idle, total))
}

/// [`cpu_ticks`] of now.
pub(crate) fn machine_ticks() -> Option<(u64, u64)> {
    cpu_ticks(&read("/proc/stat")?)
}

/// The processor time of this process so far, in ticks of [`TICKS_PER_SECOND`].
pub(crate) fn own_ticks() -> Option<u64> {
    process_ticks(&read("/proc/self/stat")?).map(|(ticks, _)| ticks)
}

/// The memory that this process holds, in bytes.
pub(crate) fn own_memory() -> Option<u64> {
    resident_bytes(&read("/proc/self/status")?)
}

/// The share of the processors that `ticks` of [`own_ticks`] are of `time`, in percent.
pub(crate) fn busy_percent(ticks: u64, time: Duration) -> u64 {
    let wall = u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
    percent(ticks, wall.saturating_mul(TICKS_PER_SECOND * cores) / 1000)
}

/// The process's fields of `/proc/self/stat` after its name: `(user + system ticks, start ticks after boot)`.
#[must_use]
pub fn process_ticks(text: &str) -> Option<(u64, u64)> {
    // The name is in parentheses and may contain spaces; field 3 (state) follows the last `)`.
    let fields: Vec<&str> = text.rsplit_once(')')?.1.split_whitespace().collect();
    let field = |number: usize| fields.get(number - 3)?.parse::<u64>().ok();
    Some((field(14)? + field(15)?, field(22)?))
}

/// Ticks since boot from `/proc/uptime`'s text (seconds with two decimals).
#[must_use]
pub fn uptime_ticks(text: &str) -> Option<u64> {
    let (seconds, hundredths) = text.split_whitespace().next()?.split_once('.')?;
    Some(
        seconds.parse::<u64>().ok()? * TICKS_PER_SECOND
            + hundredths.get(..2)?.parse::<u64>().ok()?,
    )
}

/// The soft limit of `Max open files` from `/proc/self/limits`.
#[must_use]
pub fn max_open_files(text: &str) -> Option<u64> {
    let line = text
        .lines()
        .find(|line| line.starts_with("Max open files"))?;
    line.split_whitespace().nth(3)?.parse().ok()
}

/// `VmSize` from `/proc/self/status`, in bytes.
#[must_use]
pub fn virtual_bytes(text: &str) -> Option<u64> {
    kibibytes(text, "VmSize:")
}

/// `VmRSS` from `/proc/self/status`, in bytes: the memory that this process holds.
#[must_use]
pub fn resident_bytes(text: &str) -> Option<u64> {
    kibibytes(text, "VmRSS:")
}

/// The bytes that the line `name` of `/proc/self/status` says.
fn kibibytes(text: &str, name: &str) -> Option<u64> {
    let line = text.lines().find(|line| line.starts_with(name))?;
    Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()? * 1024)
}

/// The operating system's `PRETTY_NAME` in `/etc/os-release`'s text.
#[must_use]
pub fn pretty_name(text: &str) -> Option<String> {
    let name = text
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))?;
    Some(name.trim_matches('"').to_owned())
}

/// The operating system this node runs on; `None` when it does not say.
#[must_use]
pub fn release() -> Option<String> {
    pretty_name(&read("/etc/os-release")?)
}

/// `part` of `whole` in whole percent, rounded; 0 for an empty whole.
#[must_use]
pub fn percent(part: u64, whole: u64) -> u64 {
    if whole == 0 {
        0
    } else {
        (part.min(whole) * 200 + whole) / (whole * 2)
    }
}

fn read(path: &str) -> Option<String> {
    fs::read_to_string(path).ok()
}

/// The CPU percentages of the machine and of this process since the previous call; take it once per request (since boot and since the process
/// started for the first), the process's percentage of every core together, as OpenSearch reports it.
pub fn cpu_percents() -> Option<(u64, u64)> {
    let (busy, total) = machine_ticks()?;
    let (process, started) = process_ticks(&read("/proc/self/stat")?)?;
    let now = Instant::now();
    let mut last = LAST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (busy_since, total_since, process_since, wall_ticks) = if let Some(sample) = last.as_ref() {
        let wall_ms = u64::try_from(now.duration_since(sample.at).as_millis()).unwrap_or(u64::MAX);
        (
            busy.saturating_sub(sample.busy),
            total.saturating_sub(sample.total),
            process.saturating_sub(sample.process),
            wall_ms.saturating_mul(TICKS_PER_SECOND) / 1000,
        )
    } else {
        let boot_ticks = uptime_ticks(&read("/proc/uptime")?)?;
        (busy, total, process, boot_ticks.saturating_sub(started))
    };
    *last = Some(Sample {
        at: now,
        busy,
        total,
        process,
    });
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
    Some((
        percent(busy_since, total_since),
        percent(process_since, wall_ticks * cores),
    ))
}

/// The `os` section with `cpu` from [`cpu_percents`]; `None` without `/proc/meminfo`.
#[must_use]
pub fn os(cpu: Option<(u64, u64)>) -> Option<Value> {
    let ((total, free), (swap_total, swap_free)) = meminfo(&read("/proc/meminfo")?)?;
    let mut cpu =
        json!({"percent": cpu.map_or(-1, |(machine, _)| i64::try_from(machine).unwrap_or(-1))});
    if let Some([one, five, fifteen]) = read("/proc/loadavg").as_deref().and_then(load_average) {
        cpu["load_average"] = json!({"1m": one, "5m": five, "15m": fifteen});
    }
    let used = total.saturating_sub(free);
    Some(json!({
        "timestamp": now_millis(),
        "cpu": cpu,
        "mem": {
            "total_in_bytes": total,
            "free_in_bytes": free,
            "used_in_bytes": used,
            "free_percent": percent(free, total),
            "used_percent": percent(used, total),
        },
        "swap": {
            "total_in_bytes": swap_total,
            "free_in_bytes": swap_free,
            "used_in_bytes": swap_total.saturating_sub(swap_free),
        },
    }))
}

/// The `process` section with `cpu` from [`cpu_percents`]; `None` without `/proc/self`.
#[must_use]
pub fn process(cpu: Option<(u64, u64)>) -> Option<Value> {
    let (ticks, _) = process_ticks(&read("/proc/self/stat")?)?;
    let open = fs::read_dir("/proc/self/fd").ok()?.count();
    let percent = cpu.map_or(-1, |(_, process)| i64::try_from(process).unwrap_or(-1));
    Some(json!({
        "timestamp": now_millis(),
        "open_file_descriptors": open,
        "max_file_descriptors": read("/proc/self/limits").as_deref().and_then(max_open_files).map_or(-1, |max| i64::try_from(max).unwrap_or(-1)),
        "cpu": {"percent": percent, "total_in_millis": ticks * 1000 / TICKS_PER_SECOND},
        "mem": {"total_virtual_in_bytes": read("/proc/self/status").as_deref().and_then(virtual_bytes).unwrap_or(0)},
    }))
}

/// The `fs` section for the file system that holds `data_dir`; `None` when it cannot be read.
#[must_use]
pub fn fs(data_dir: &Path) -> Option<Value> {
    let stats = fs4::statvfs(data_dir).ok()?;
    let sizes = json!({
        "total_in_bytes": stats.total_space(),
        "free_in_bytes": stats.free_space(),
        "available_in_bytes": stats.available_space(),
        "cache_reserved_in_bytes": 0,
    });
    let path = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let mut data = sizes.clone();
    data["path"] = json!(path.display().to_string());
    Some(json!({
        "timestamp": now_millis(),
        "total": sizes,
        "data": [data],
        "io_stats": {},
    }))
}

#[cfg(test)]
mod tests;
