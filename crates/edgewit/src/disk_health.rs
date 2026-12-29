//! Whether the disk under `data_dir` still takes writes (ADR 0478), as OpenSearch's `FsHealthService`: every minute the
//! node writes a small file, brings it to the disk and removes it. A disk that turned read-only fails that, one that
//! hangs never ends it. In a cluster such a node is then left out until it is well again (`cluster::unwell`).

use std::{
    fs::{self, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::task::JoinHandle;

use crate::{
    cluster::{Cluster, unwell},
    cluster_settings::Store,
    node::Node,
};

pub const ENABLED: &str = "monitor.fs.health.enabled";
/// How long a check may take before the disk counts as failed, and its default.
pub const TIMEOUT: &str = "monitor.fs.health.healthy_timeout_threshold";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a check may take before the log says so, and its default.
pub const SLOW: &str = "monitor.fs.health.slow_path_logging_threshold";
const DEFAULT_SLOW: Duration = Duration::from_secs(5);

/// The file that a check writes in `data_dir`.
const FILE: &str = ".edgewit_temp_file";

/// How often the node looks at its check, and tells the cluster manager about a disk that failed.
const LOOK: Duration = Duration::from_millis(500);

/// How long checks may take, and whether there are any.
#[derive(Debug, Clone, Copy)]
struct Rules {
    is_on: bool,
    timeout: Duration,
    slow: Duration,
}

impl Rules {
    fn of(settings: &Store) -> Self {
        let time = |name, default| {
            let set = settings.get(name);
            set.and_then(|text| crate::params::duration(&text))
                .unwrap_or(default)
        };
        Self {
            is_on: settings.get(ENABLED).is_none_or(|on| on == "true"),
            timeout: time(TIMEOUT, DEFAULT_TIMEOUT),
            slow: time(SLOW, DEFAULT_SLOW),
        }
    }
}

/// What the last check found, and the one that runs.
#[derive(Debug, Default)]
struct Health {
    running: Option<Instant>,
    /// Why the last check that ended failed.
    failed: Option<String>,
}

impl Health {
    /// Notes how the check of `path` ended, and says so in the log when it failed or was slow.
    fn ended(&mut self, path: &Path, result: io::Result<()>, rules: Rules) {
        let took = self
            .running
            .take()
            .map_or(Duration::ZERO, |at| at.elapsed());
        let (path, took_ms) = (path.display(), took.as_millis());
        self.failed = match result {
            Err(err) => Some(format!("health check of [{path}] failed: {err}")),
            Ok(()) if took > rules.timeout => Some(format!(
                "health check of [{path}] failed, took [{took_ms}ms] which is above the healthy threshold of [{}ms]",
                rules.timeout.as_millis()
            )),
            Ok(()) => None,
        };
        if let Some(why) = &self.failed {
            tracing::error!("{why}");
        } else if took > rules.slow {
            tracing::warn!(
                "health check of [{path}] took [{took_ms}ms] which is above the warn threshold of [{}ms]",
                rules.slow.as_millis()
            );
        }
    }

    /// Why the disk counts as failed now.
    fn why(&self, rules: Rules) -> Option<&str> {
        if !rules.is_on {
            return None;
        }
        if self.running.is_some_and(|at| at.elapsed() > rules.timeout) {
            return Some("healthy threshold breached");
        }
        self.failed.as_deref()
    }
}

/// Checks the disk of `node` again and again until the process ends, and keeps a node of `cluster` out of it while its
/// disk fails.
pub async fn run(node: Arc<Node>, cluster: Option<Arc<Cluster>>) {
    let interval = node.disk_checks.interval();
    let mut health = Health::default();
    let mut check: Option<JoinHandle<io::Result<()>>> = None;
    let mut due = Instant::now();
    loop {
        let rules = Rules::of(&node.settings);
        if let Some(ended) = check.take_if(|check| check.is_finished()) {
            let result = ended.await.unwrap_or_else(|err| Err(io::Error::other(err)));
            health.ended(&node.data_dir, result, rules);
            due = Instant::now() + interval;
        }
        if rules.is_on && check.is_none() && due <= Instant::now() {
            health.running = Some(Instant::now());
            let path = node.data_dir.clone();
            check = Some(tokio::task::spawn_blocking(move || write(&path)));
        }
        if let Some(cluster) = &cluster {
            unwell::tell(cluster, health.why(rules)).await;
        }
        tokio::time::sleep(LOOK.min(interval)).await;
    }
}

/// Writes a file in `dir` to the disk and removes it.
fn write(dir: &Path) -> io::Result<()> {
    let path: PathBuf = dir.join(FILE);
    match fs::remove_file(&path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
        _ => {}
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(b"edgewit")?;
    file.sync_all()?;
    drop(file);
    fs::remove_file(&path)
}

#[cfg(test)]
mod tests;
