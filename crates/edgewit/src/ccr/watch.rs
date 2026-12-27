//! The auto-follow rules at work (ADR 0089): while this node is the cluster manager, it asks each rule's remote
//! cluster every [`POLL`] for the leader indices its pattern matches, and starts a follower for each one that has
//! none, as `_start` would. A leader whose follower failed to start is left alone until [`RETRY`] has passed. What
//! each rule did is kept in memory, as the plugin's task keeps it, and answers `autofollow_stats`.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

use super::{
    begin::{self, Start},
    leader::{self, Answer, Ask},
    rules::{self, Rule},
};
use crate::{cluster::route::Context, remote::configured};

/// How often a rule asks its remote cluster, as the plugin's `plugins.replication.autofollow.fetch_poll_interval`.
pub const POLL: Duration = Duration::from_secs(30);

/// How long a leader whose follower failed to start is left alone, as `plugins.replication.autofollow.retry_poll_interval`.
pub const RETRY: Duration = Duration::from_secs(60 * 60);

/// How often the manager looks for a rule that is due.
const TICK: Duration = Duration::from_secs(1);

/// What one rule did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stat {
    /// The followers it started.
    pub success: u64,
    /// The followers that failed to start in its last poll.
    pub failed: u64,
    /// The leader indices whose followers failed to start, left alone until [`RETRY`] passes.
    pub failed_indices: BTreeSet<String>,
    /// The polls that could not reach the remote cluster.
    pub failed_leader_calls: u64,
    /// When it last polled, in milliseconds since the epoch.
    pub last_execution_time: u64,
    last: Option<Instant>,
    failed_since: Option<Instant>,
}

/// The rules' stats, by remote cluster and rule name.
#[derive(Debug, Default)]
pub struct Stats(Mutex<BTreeMap<(String, String), Stat>>);

impl Stats {
    fn with<T>(&self, f: impl FnOnce(&mut BTreeMap<(String, String), Stat>) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// `rule`'s stats.
    fn of(&self, rule: &Rule) -> Stat {
        self.with(|stats| stats.get(&key(rule)).cloned().unwrap_or_default())
    }

    /// The `autofollow_stats` answer for `rules`: their totals, then each one.
    #[must_use]
    pub fn render(&self, rules: &[Rule]) -> Value {
        let each: Vec<(&Rule, Stat)> = rules.iter().map(|rule| (rule, self.of(rule))).collect();
        let failed: BTreeSet<&String> = each
            .iter()
            .flat_map(|(_, stat)| &stat.failed_indices)
            .collect();
        json!({
            "num_success_start_replication": each.iter().map(|(_, stat)| stat.success).sum::<u64>(),
            "num_failed_start_replication": each.iter().map(|(_, stat)| stat.failed).sum::<u64>(),
            "num_failed_leader_calls": each.iter().map(|(_, stat)| stat.failed_leader_calls).sum::<u64>(),
            "failed_indices": failed,
            "autofollow_stats": each.iter().map(|(rule, stat)| json!({
                "name": rule.name,
                "pattern": rule.pattern,
                "leader_alias": rule.leader_alias,
                "num_success_start_replication": stat.success,
                "num_failed_start_replication": stat.failed,
                "num_failed_leader_calls": stat.failed_leader_calls,
                "failed_indices": stat.failed_indices,
                "last_execution_time": stat.last_execution_time,
            })).collect::<Vec<_>>(),
        })
    }
}

fn key(rule: &Rule) -> (String, String) {
    (rule.leader_alias.clone(), rule.name.clone())
}

/// Polls the rules that are due every [`TICK`] while this node is the cluster manager. Another node forgets what its
/// rules did, as a moved plugin task does.
pub async fn run(context: Arc<Context>) {
    let mut every = tokio::time::interval(TICK);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        let stats = &context.cluster.autofollow;
        if !context.cluster.is_leader() {
            stats.with(BTreeMap::clear);
            continue;
        }
        // A read-only cluster gets no replayed writes and no new followers (ADR 0133).
        if context.node.settings.guards().blocked() {
            continue;
        }
        let rules = match rules::load(&context.node.data_dir) {
            Ok(rules) => rules,
            Err(err) => {
                tracing::warn!("auto-follow: cannot read {}: {err}", rules::FILE);
                continue;
            }
        };
        let keys: BTreeSet<(String, String)> = rules.iter().map(key).collect();
        stats.with(|stats| stats.retain(|key, _| keys.contains(key)));
        for rule in rules {
            if stats
                .of(&rule)
                .last
                .is_none_or(|last| last.elapsed() >= POLL)
            {
                poll(&context, &rule).await;
            }
        }
    }
}

/// Asks `rule`'s remote cluster for its leader indices and starts the followers they lack.
async fn poll(context: &Arc<Context>, rule: &Rule) {
    let stats = &context.cluster.autofollow;
    stats.with(|stats| {
        let stat = stats.entry(key(rule)).or_default();
        if stat
            .failed_since
            .is_some_and(|since| since.elapsed() >= RETRY)
        {
            stat.failed_indices.clear();
            stat.failed_since = None;
        }
    });
    let remote = configured(&context.cluster.settings.flat()).remove(&rule.leader_alias);
    let leaders = match &remote {
        Some(remote) => {
            let ask = Ask {
                index: rule.pattern.clone(),
                since: None,
                size: 0,
                user: rule.user.clone(),
            };
            match leader::ask(&context.cluster, remote, leader::INDICES, &ask).await {
                Ok(Answer::Indices(names)) => Some(names),
                _ => None,
            }
        }
        None => None,
    };
    let (mut started, mut failed) = (Vec::new(), Vec::new());
    if let (Some(remote), Some(leaders)) = (remote, leaders) {
        let catalog = context.engine.catalog();
        let known = stats.of(rule);
        for leader_index in due(rule, &leaders, |name| catalog.contains(name), &known) {
            let start = Start {
                index: rule.follower(&leader_index),
                leader_index: leader_index.clone(),
                user: rule.user.clone(),
                settings: rule.settings.clone(),
            };
            match start_one(context, &remote, start).await {
                Ok(()) => started.push(leader_index),
                Err(reason) => {
                    tracing::warn!(
                        "auto-follow [{}:{}] cannot follow [{leader_index}]: {reason}",
                        rule.leader_alias,
                        rule.name
                    );
                    failed.push(leader_index);
                }
            }
        }
    } else {
        stats.with(|stats| stats.entry(key(rule)).or_default().failed_leader_calls += 1);
    }
    stats.with(|stats| {
        let stat = stats.entry(key(rule)).or_default();
        stat.success += started.len() as u64;
        stat.failed = failed.len() as u64;
        if !failed.is_empty() && stat.failed_since.is_none() {
            stat.failed_since = Some(Instant::now());
        }
        stat.failed_indices.extend(failed);
        stat.last = Some(Instant::now());
        stat.last_execution_time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
    });
}

/// The leaders of `leaders` whose followers `rule` should start: those without a follower index yet that have not
/// failed lately.
fn due(rule: &Rule, leaders: &[String], exists: impl Fn(&str) -> bool, stat: &Stat) -> Vec<String> {
    leaders
        .iter()
        .filter(|leader| !exists(&rule.follower(leader)) && !stat.failed_indices.contains(*leader))
        .cloned()
        .collect()
}

/// Starts one follower as the manager, under the metadata lock once the leader answered, and publishes it.
async fn start_one(
    context: &Arc<Context>,
    remote: &crate::remote::Remote,
    start: Start,
) -> Result<(), String> {
    let leader = match begin::ask(&context.cluster, remote, &start).await {
        Ok(leader) => leader,
        Err(response) => return Err(super::follow::reason(response).await),
    };
    let _metadata = context.cluster.lock_metadata().await;
    let dir = &context.node.data_dir;
    if let Err(response) = begin::create(&context.engine, dir, &remote.alias, leader, start).await {
        return Err(super::follow::reason(response).await);
    }
    crate::cluster::sync::publish(&context.cluster, &context.engine, &context.node)
        .await
        .map(|_| ())
}

#[cfg(test)]
mod tests;
