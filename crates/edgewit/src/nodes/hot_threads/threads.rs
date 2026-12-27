//! The threads of this process, as Linux reports them.

use std::{fs, time::Duration};

use super::Asked;

/// A thread and how long it ran on a processor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Thread {
    pub id: u32,
    pub name: String,
    pub busy: Duration,
}

/// Every thread with the time it ran since it started; none where the system does not tell.
pub(super) fn list() -> Vec<Thread> {
    let Ok(entries) = fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    let threads = entries.flatten().filter_map(|entry| {
        let path = entry.path();
        let spent = fs::read_to_string(path.join("schedstat")).ok()?;
        Some(Thread {
            id: entry.file_name().to_str()?.parse().ok()?,
            name: fs::read_to_string(path.join("comm"))
                .ok()?
                .trim_end()
                .to_owned(),
            busy: Duration::from_nanos(spent.split(' ').next()?.parse().ok()?),
        })
    });
    threads.collect()
}

/// The threads that ran the most between `before` and `after`, as many as `asked` wants. One that did not run is idle.
pub(super) fn busiest(before: &[Thread], after: &[Thread], asked: &Asked) -> Vec<Thread> {
    let ran = after.iter().filter_map(|thread| {
        let start = before.iter().find(|start| start.id == thread.id)?;
        Some(Thread {
            busy: thread.busy.saturating_sub(start.busy),
            ..thread.clone()
        })
    });
    let mut ran: Vec<Thread> = ran
        .filter(|thread| !asked.ignores_idle || !thread.busy.is_zero())
        .collect();
    ran.sort_by_key(|thread| (std::cmp::Reverse(thread.busy), thread.id));
    ran.truncate(usize::try_from(asked.threads).unwrap_or(0));
    ran
}
