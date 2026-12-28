//! The searches that run on this node, or its parts of them, with what they cost. While any runs, [`watch`] looks at each
//! group again and again and stops the most expensive searches of one that is past its limits.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, OnceLock, atomic::AtomicBool},
    time::{Duration, Instant},
};

use edgewit_core::{
    aggs::{self, values::count_f64},
    breaker,
    error::{ErrorKind, IndexError},
    meter::{self, Meter},
    stop::Signal,
};
use edgewit_workload::{
    group::{Group, Mode},
    limits::Resource,
    search_settings,
};

use super::{
    admission::{self, Joined},
    pressure,
    settings::{self, Mode as Management},
    state::lock,
};
use crate::{
    error::OpenSearchError,
    insights::cost::{Costs, Usage, nanos},
    memory,
    node::Node,
    nodes_stats::system,
    tasks::{
        self,
        search::{BY_REQUEST, Running, Search},
    },
};

/// The share of the machine's processors from which it has too much to do, in percent.
const BUSY: u64 = 90;

/// The share of the memory that the searches keep from which the node has too much to do.
const FULL: f64 = 0.7;

/// The searches that run.
#[derive(Debug, Default)]
pub(super) struct Jobs {
    pub(super) running: HashMap<u64, Arc<Job>>,
    last: u64,
    is_watched: bool,
    /// How many looks in a row found the node with too much to do, and how many it takes.
    streak: (u32, u32),
    /// The busy and all processor times of the machine at the last look.
    ticks: (u64, u64),
}

impl Jobs {
    pub(super) fn is_in_duress(&self) -> bool {
        let (seen, needed) = self.streak;
        needed > 0 && seen >= needed
    }
}

#[derive(Debug)]
pub(super) struct Job {
    pub(super) group: String,
    /// The search that it is a part of.
    pub(super) parent: Option<String>,
    pub(super) meter: Arc<Meter>,
    pub(super) since: Instant,
    stop: Signal,
    /// Why it was stopped.
    pub(super) stopped: OnceLock<String>,
    /// Whether the log says that it uses too much.
    pub(super) is_named: AtomicBool,
}

impl Job {
    /// Stops it because of `reason`, unless something else stopped it before.
    pub(super) fn cancel(&self, reason: String) -> bool {
        let is_first = self.stopped.set(reason).is_ok();
        if is_first {
            self.stop.stop();
        }
        is_first
    }
}

impl Job {
    /// The share of the node's `resource` that it used since it started, of `all`: cores or bytes.
    fn usage(&self, resource: Resource, all: f64) -> f64 {
        match resource {
            Resource::Cpu => {
                let elapsed = self.since.elapsed().as_secs_f64();
                if elapsed > 0.0 {
                    self.meter.cpu().as_secs_f64() / elapsed / all
                } else {
                    0.0
                }
            }
            Resource::Memory | Resource::NativeMemory => count_f64(self.meter.bytes()) / all,
        }
    }
}

/// A search that is counted as running until this is dropped.
pub(crate) struct Started {
    node: Arc<Node>,
    number: u64,
    job: Arc<Job>,
    costs: Costs,
    max_buckets: Option<usize>,
    /// Its place among the tasks.
    listed: Option<Running>,
}

/// Tells whether a search was stopped, after it ended.
pub(crate) struct Watched(Arc<Job>);

/// A number for a search that runs inside of another on `node`.
pub(crate) fn number(node: &Node) -> u64 {
    let mut jobs = lock(&node.workload.jobs);
    jobs.last += 1;
    jobs.last
}

/// Counts the search of `indices` that `stop` stops as running, when a request made it. Without `indices` it searches those of
/// the whole search.
pub(crate) fn start(stop: &Signal, indices: &str) -> Option<Started> {
    let joined = admission::current()?;
    let node = Arc::clone(joined.node());
    let job = Arc::new(Job {
        group: joined.id().to_owned(),
        parent: joined.task().map(|(id, _)| id.clone()),
        meter: Arc::default(),
        since: Instant::now(),
        stop: stop.clone(),
        stopped: OnceLock::new(),
        is_named: AtomicBool::new(false),
    });
    let listed = list(&joined, &job, indices);
    let mut jobs = lock(&node.workload.jobs);
    jobs.last += 1;
    let number = jobs.last;
    jobs.running.insert(number, Arc::clone(&job));
    if !std::mem::replace(&mut jobs.is_watched, true) {
        tokio::spawn(watch(Arc::clone(&node)));
    }
    drop(jobs);
    pressure::watch(&node);
    Some(Started {
        number,
        job,
        max_buckets: most_of(&joined),
        costs: joined.costs().clone(),
        node,
        listed,
    })
}

/// Lists `job`, which searches `indices`, as a task: a part of the search `joined`.
fn list(joined: &Joined, job: &Arc<Job>, indices: &str) -> Option<Running> {
    let tasks = joined.node().tasks.get()?;
    let (parent, searched) = joined.task().cloned().unzip();
    let searched = searched.filter(|_| indices.is_empty());
    let searched = searched.unwrap_or_else(|| indices.into());
    let stopped = Arc::clone(job);
    let stop = move || {
        stopped.cancel(BY_REQUEST.to_owned());
    };
    let describe = move || format!("indices[{searched}]");
    let part = Search::part(Arc::clone(&job.meter), Box::new(describe), Box::new(stop));
    Some(tasks::search::start(tasks, part, parent))
}

/// The most buckets that a search of the group which runs here may answer with, if the group says so.
pub(crate) fn max_buckets() -> Option<usize> {
    most_of(&admission::current()?)
}

fn most_of(joined: &Joined) -> Option<usize> {
    search_settings::max_buckets(&joined.group()?.settings)
}

/// Refuses a node's part of a search whose group is past its limits here.
///
/// # Errors
///
/// OpenSearch's 429.
pub(crate) fn refuse_contended() -> Result<(), OpenSearchError> {
    admission::current().map_or(Ok(()), |joined| joined.refuse_contended())
}

impl Started {
    pub(crate) fn watched(&self) -> Watched {
        Watched(Arc::clone(&self.job))
    }

    /// Runs `search` with the limits of its group.
    pub(crate) fn run<T>(self, search: impl FnOnce() -> T) -> T {
        let meter = Arc::clone(&self.job.meter);
        meter::measured(meter, || aggs::with_max_buckets(self.max_buckets, search))
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        lock(&self.node.workload.jobs).running.remove(&self.number);
        self.node.workload.tally(&self.job.group).completed();
        let meter = &self.job.meter;
        // The whole search may be what was stopped.
        let is_stopped = self.job.stop.is_stopped();
        pressure::done(&self.node, false, meter.bytes(), is_stopped);
        self.costs.add(Usage {
            node: self.node.id.clone(),
            number: self.listed.as_ref().map_or(self.number, |task| task.number),
            nanos: nanos(meter),
            bytes: meter.bytes(),
        });
    }
}

impl Watched {
    /// Fails for a search that was stopped because of its group.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for a search that was cancelled.
    pub(crate) fn check(&self) -> Result<(), OpenSearchError> {
        self.0.stopped.get().map_or(Ok(()), |reason| {
            let reason = format!("cancelled task with reason: {reason}");
            let error = IndexError::of(ErrorKind::TaskCancelledException, reason);
            Err(error.on_no_shard().into())
        })
    }
}

/// Counts a part of the search `parent` in `group` as running on `node`, which nothing runs, with what it cost.
#[cfg(test)]
pub(super) fn idle(node: &Node, parent: &str, group: &str) -> Arc<Job> {
    let job = Arc::new(Job {
        group: group.to_owned(),
        parent: Some(parent.to_owned()),
        meter: Arc::default(),
        since: Instant::now(),
        stop: Signal::default(),
        stopped: OnceLock::new(),
        is_named: AtomicBool::new(false),
    });
    let mut jobs = lock(&node.workload.jobs);
    jobs.last += 1;
    let number = jobs.last;
    jobs.running.insert(number, Arc::clone(&job));
    job
}

/// Looks at the running searches of `node` until none is left.
async fn watch(node: Arc<Node>) {
    loop {
        let interval = node.settings.value(settings::INTERVAL).parse();
        tokio::time::sleep(Duration::from_millis(interval.unwrap_or(1000))).await;
        if !look(&node) {
            return;
        }
    }
}

/// Notes how much each group uses and stops searches of those that use too much. Whether any search runs.
fn look(node: &Node) -> bool {
    let running: Vec<Arc<Job>> = {
        let mut jobs = lock(&node.workload.jobs);
        if jobs.running.is_empty() {
            jobs.is_watched = false;
            jobs.streak = (0, 0);
        } else {
            let before = jobs.ticks;
            jobs.ticks = system::machine_ticks().unwrap_or(before);
            let needed = node.settings.value(settings::STREAK).parse().unwrap_or(3);
            let seen = if is_busy(before, jobs.ticks) {
                jobs.streak.0 + 1
            } else {
                0
            };
            jobs.streak = (seen, needed);
        }
        jobs.running.values().map(Arc::clone).collect()
    };
    let is_measured = Management::of(&node.settings) != Management::Disabled;
    let mut by_group: BTreeMap<&str, Vec<&Arc<Job>>> = BTreeMap::new();
    for job in running.iter().filter(|_| is_measured) {
        by_group.entry(&job.group).or_default().push(job);
    }
    let kept = node.workload.kept();
    let ids = kept.groups.iter().map(|group| group.id.as_str());
    for id in ids.chain([edgewit_workload::DEFAULT_GROUP]) {
        let jobs = by_group.get(id).map_or([].as_slice(), Vec::as_slice);
        let tally = node.workload.tally(id);
        for resource in Resource::MEASURED {
            let all = whole(resource);
            let costs = jobs.iter().map(|job| job.usage(resource, all));
            let usage = costs.fold(0.0, |sum, cost| sum + cost);
            tally.counts().of(resource).current_usage = usage;
        }
        if let Some(group) = kept.groups.get(id) {
            enforce(node, group, jobs);
        }
    }
    !running.is_empty()
}

/// Whether the machine has too much to do, with the processor times of the last look and of this one.
fn is_busy((busy, all): (u64, u64), (busy_now, all_now): (u64, u64)) -> bool {
    let (busy, all) = (busy_now.saturating_sub(busy), all_now.saturating_sub(all));
    let cpu = all > 0 && busy * 100 >= all * BUSY;
    let (_, used, _) = breaker::stats();
    cpu || count_f64(used) / whole(Resource::Memory) >= FULL
}

/// All that the node has of `resource`.
pub(super) fn whole(resource: Resource) -> f64 {
    match resource {
        Resource::Cpu => {
            let cores = std::thread::available_parallelism().map_or(1, usize::from);
            f64::from(u32::try_from(cores).unwrap_or(u32::MAX))
        }
        Resource::Memory | Resource::NativeMemory => {
            memory::total().map_or(f64::INFINITY, |bytes| count_f64(bytes.max(1)))
        }
    }
}

/// Stops as many of `jobs`, the most expensive first, as `group` needs to come back below its limits.
fn enforce(node: &Node, group: &Group, jobs: &[&Arc<Job>]) {
    let is_due = Management::of(&node.settings) == Management::Enabled
        && match group.mode {
            Mode::Enforced => true,
            Mode::Soft => lock(&node.workload.jobs).is_in_duress(),
            Mode::Monitor => false,
        };
    if !is_due {
        return;
    }
    let tally = node.workload.tally(&group.id);
    for resource in Resource::MEASURED {
        let Some(limit) = group.limits.get(&resource) else {
            continue;
        };
        let used = tally.counts().of(resource).current_usage;
        let mut excess = used - limit * settings::threshold(&node.settings, resource, true);
        let all = whole(resource);
        let mut costs: Vec<(f64, &&Arc<Job>)> = jobs
            .iter()
            .map(|job| (job.usage(resource, all), job))
            .collect();
        costs.sort_by(|(one, _), (other, _)| other.total_cmp(one));
        for (cost, job) in costs {
            if excess <= 0.0 {
                break;
            }
            excess -= cost;
            let reason = format!(
                "WorkloadGroup ID : {} breached the resource limit: ({used} > {limit}) for resource type : {}",
                group.id,
                resource.name()
            );
            if job.cancel(reason) {
                let mut counts = tally.counts();
                counts.total_cancellations += 1;
                counts.of(resource).cancellations += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests;
