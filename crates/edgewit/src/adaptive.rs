//! Adaptive replica selection (ADR 0210): what this node learned about each node it asked to search, and which copy of
//! a shard is likely to answer first. OpenSearch's formula, from the paper on C3 (Suresh et al., NSDI 2015).
//! <https://docs.opensearch.org/3.10/api-reference/nodes-apis/nodes-stats/#adaptive_selection>

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use axum::http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Map, Value, json};

/// How much the newest answer counts in an average.
const ALPHA: f64 = 0.3;

/// What a node says about itself when it answers a search of another; an older node says nothing.
const HEADER: HeaderName = HeaderName::from_static("x-edgewit-load");

/// How busy a node was when it answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Load {
    /// How long it worked on its part of the search, without the wait before.
    pub service: Duration,
    /// How many searches waited there.
    pub queue: usize,
}

impl Load {
    /// Tells the coordinating node.
    pub fn write(self, headers: &mut HeaderMap) {
        let text = format!("{},{}", self.service.as_nanos(), self.queue);
        if let Ok(value) = HeaderValue::from_str(&text) {
            headers.insert(HEADER, value);
        }
    }

    /// What the node that answered with `headers` said.
    #[must_use]
    pub fn read(headers: &HeaderMap) -> Option<Self> {
        let (service, queue) = headers.get(HEADER)?.to_str().ok()?.split_once(',')?;
        Some(Self {
            service: Duration::from_nanos(service.parse().ok()?),
            queue: queue.parse().ok()?,
        })
    }
}

/// The averages of a node's answers; the times are milliseconds for a shard.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Averages {
    queue: f64,
    service: f64,
    response: f64,
}

impl Averages {
    /// Each value of this and `other`, put together by `with`.
    fn zip(self, other: Self, with: impl Fn(f64, f64) -> f64) -> Self {
        Self {
            queue: with(self.queue, other.queue),
            service: with(self.service, other.service),
            response: with(self.response, other.response),
        }
    }

    /// The lower, the sooner the node is likely to answer, with `outgoing` searches of this node under way there and
    /// `clients` nodes that ask as many.
    fn rank(self, outgoing: usize, clients: usize) -> f64 {
        let waiting = 1.0 + count(outgoing) * count(clients) + self.queue;
        self.response - self.service + waiting.powi(3) * self.service
    }
}

fn count(number: usize) -> f64 {
    u32::try_from(number).map_or(f64::MAX, f64::from)
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Asked {
    averages: Option<Averages>,
    /// The searches under way there.
    outgoing: usize,
}

/// What this node knows about each node it asked, by node id.
#[derive(Debug, Default)]
pub struct Adaptive(Mutex<BTreeMap<String, Asked>>);

impl Adaptive {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Asked>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes that `node` is asked now to search `shards` shards.
    #[must_use]
    pub fn ask(self: &Arc<Self>, node: &str, shards: usize) -> Asking {
        self.lock().entry(node.to_owned()).or_default().outgoing += 1;
        Asking {
            adaptive: Arc::clone(self),
            node: node.to_owned(),
            shards: count(shards.max(1)),
            since: Instant::now(),
        }
    }

    /// Ranks the copies of a search's shards, in a cluster of `clients` data nodes.
    #[must_use]
    pub fn ranks(self: &Arc<Self>, clients: usize) -> Ranks {
        Ranks {
            adaptive: Arc::clone(self),
            planned: BTreeMap::new(),
            clients,
        }
    }

    /// `adaptive_selection` of `_nodes/stats`: the nodes that answered.
    #[must_use]
    pub fn stats(&self) -> Value {
        let asked = self.lock();
        let stats = asked.iter().filter_map(|(node, asked)| {
            let averages = asked.averages?;
            let nanos = |millis: f64| Duration::from_secs_f64(millis / 1000.0).as_nanos();
            let shown = json!({
                "outgoing_searches": asked.outgoing,
                "avg_queue_size": format!("{:.0}", averages.queue).parse::<u64>().ok(),
                "avg_service_time_ns": u64::try_from(nanos(averages.service)).unwrap_or(u64::MAX),
                "avg_response_time_ns": u64::try_from(nanos(averages.response)).unwrap_or(u64::MAX),
                "rank": format!("{:.1}", averages.rank(asked.outgoing, 1)),
            });
            Some((node.clone(), shown))
        });
        Value::Object(stats.collect::<Map<_, _>>())
    }
}

/// A search under way on a node.
#[derive(Debug)]
pub struct Asking {
    adaptive: Arc<Adaptive>,
    node: String,
    shards: f64,
    since: Instant,
}

impl Asking {
    /// Notes the node's answer, and how busy it said it was. One that said nothing counts as working all along.
    pub fn answered(self, load: Option<Load>) {
        let elapsed = self.since.elapsed();
        let load = load.unwrap_or(Load {
            service: elapsed,
            queue: 0,
        });
        let of_a_shard = |time: Duration| time.as_secs_f64() * 1000.0 / self.shards;
        let newest = Averages {
            queue: count(load.queue),
            service: of_a_shard(load.service),
            response: of_a_shard(elapsed.max(load.service)),
        };
        if let Some(asked) = self.adaptive.lock().get_mut(&self.node) {
            asked.averages = Some(asked.averages.map_or(newest, |averages| {
                averages.zip(newest, |old, new| old + ALPHA * (new - old))
            }));
        }
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        if let Some(asked) = self.adaptive.lock().get_mut(&self.node) {
            asked.outgoing -= 1;
        }
    }
}

/// The choice of copies for one search.
#[derive(Debug, Clone)]
pub struct Ranks {
    adaptive: Arc<Adaptive>,
    /// The shards this search will ask each node for, which count as searches under way.
    planned: BTreeMap<String, usize>,
    clients: usize,
}

impl Ranks {
    /// The node of `nodes` to ask, in the order of preference among equals: one nothing is known about, else the one that
    /// ranks first. One that was asked and has not answered yet comes last. The others move halfway to the best, so a
    /// node that was slow once is tried again.
    pub fn best(&mut self, nodes: &[&str]) -> Option<usize> {
        let mut asked = self.adaptive.lock();
        let averages = |node: &str| asked.get(node).and_then(|asked| asked.averages);
        let ranked = nodes.iter().enumerate().map(|(at, node)| {
            let under_way = asked.get(*node).map_or(0, |asked| asked.outgoing);
            let outgoing = under_way + self.planned.get(*node).copied().unwrap_or(0);
            let rank = match averages(node) {
                Some(averages) => averages.rank(outgoing, self.clients),
                None if outgoing == 0 => f64::NEG_INFINITY,
                None => f64::MAX,
            };
            (at, rank)
        });
        let (best, _) = ranked.min_by(|(_, one), (_, other)| one.total_cmp(other))?;
        if let Some(winner) = averages(nodes[best]) {
            for node in nodes.iter().filter(|node| **node != nodes[best]) {
                if let Some(averages) = asked
                    .get_mut(*node)
                    .and_then(|asked| asked.averages.as_mut())
                {
                    *averages = averages.zip(winner, f64::midpoint);
                }
            }
        }
        drop(asked);
        *self.planned.entry(nodes[best].to_owned()).or_default() += 1;
        Some(best)
    }
}

#[cfg(test)]
mod tests;
