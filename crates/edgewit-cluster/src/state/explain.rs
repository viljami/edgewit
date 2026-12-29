//! Why a shard copy may or may not be on a node (ADR 0059): the allocation deciders allocation applies, each with
//! OpenSearch's decider name and its reason, for `_cluster/allocation/explain`.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
};

use super::{
    ClusterState, Copies,
    allocation::neighbour,
    awareness::{Placing, Spread},
    balancing::BY_HOST,
    disk::{Level, Watermark},
    drain::REFUSAL,
    enable::Copy,
    load::Load,
    search,
};

/// The version that applies allocation filters (ADR 0057).
const FILTERS_SINCE: (u64, u64) = (3, 18);

/// One decider's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decider {
    /// OpenSearch's name for it, such as `same_shard`.
    pub name: &'static str,
    pub yes: bool,
    pub explanation: String,
}

impl Decider {
    fn new(name: &'static str, refusal: Option<String>, yes: impl Into<String>) -> Self {
        match refusal {
            Some(explanation) => Self {
                name,
                yes: false,
                explanation,
            },
            None => Self {
                name,
                yes: true,
                explanation: yes.into(),
            },
        }
    }
}

/// What a node is asked about a copy.
#[derive(Debug, Clone, Copy)]
pub enum Ask<'a> {
    /// May it take the copy, unassigned now: a primary or a replica.
    Allocate { primary: bool },
    /// May it take a copy that only searches (ADR 0144).
    Search,
    /// May the copy stay on it.
    Remain,
    /// May it take the copy now on `from`.
    Move { from: &'a String },
}

/// The deciders over one cluster state.
pub struct Deciders<'a> {
    state: &'a ClusterState,
    levels: BTreeMap<String, Level>,
    data: usize,
    spread: Spread,
    load: Load,
    drained: BTreeSet<String>,
    hosts: BTreeMap<String, String>,
    manual: bool,
}

impl<'a> Deciders<'a> {
    /// The deciders as allocation applies them to `state`.
    #[must_use]
    pub fn new(state: &'a ClusterState) -> Self {
        let data: Vec<&String> = state
            .members
            .values()
            .filter(|member| state.is_holder(member))
            .map(|member| &member.id)
            .collect();
        let levels = state
            .metadata
            .disk
            .levels(&state.disk, data.len())
            .into_iter()
            .map(|(node, level)| (node.clone(), level))
            .collect();
        let spread = Spread::new(state, data.iter().copied());
        Self {
            state,
            levels,
            data: data.len(),
            spread,
            load: Load::new(state),
            drained: state.drained(),
            hosts: state.hosts(),
            manual: false,
        }
    }

    /// The deciders for a `_cluster/reroute` command, which `cluster.routing.allocation.enable` does not stop.
    #[must_use]
    pub fn manual(state: &'a ClusterState) -> Self {
        Self {
            manual: true,
            ..Self::new(state)
        }
    }

    /// Every decider's answer for a copy of shard `shard` of index `uuid`, held as `copies`, on `node`.
    #[must_use]
    pub fn decide(
        &self,
        uuid: &String,
        shard: usize,
        copies: &Copies,
        node: &String,
        ask: Ask<'_>,
    ) -> Vec<Decider> {
        let mut deciders = Vec::new();
        if let Ask::Allocate { primary: false } = ask {
            let active = copies
                .primary
                .as_ref()
                .is_some_and(|primary| self.state.live.contains(primary));
            deciders.push(Decider::new(
                "replica_after_primary_active",
                (!active).then(|| "primary shard for this replica is not yet active".to_owned()),
                "primary shard for this replica is already active",
            ));
        }
        if let Some(copy) = placed(copies, ask) {
            deciders.push(self.enable(uuid, copy));
        }
        if !matches!(ask, Ask::Remain) {
            deciders.push(self.same_shard(uuid, shard, copies, node));
        }
        let search = match ask {
            Ask::Allocate { .. } => false,
            Ask::Search => true,
            Ask::Remain => copies.search.nodes.contains(node),
            Ask::Move { from } => copies.search.nodes.contains(from),
        };
        deciders.extend(self.pool(uuid, node, search));
        deciders.push(self.filter(uuid, node));
        deciders.push(self.disk(uuid, node, ask));
        let placing = match ask {
            Ask::Allocate { .. } | Ask::Search => Placing::New,
            Ask::Remain => Placing::Stays,
            Ask::Move { from } => Placing::From(from),
        };
        let adding = !matches!(ask, Ask::Remain);
        deciders.push(Decider::new(
            "shards_limit",
            self.state.over_limit(&self.load, uuid, node, adding),
            self.state.within_limit(&self.load, uuid, node),
        ));
        deciders.push(self.awareness(uuid, copies, node, placing));
        let is_primary = match ask {
            Ask::Allocate { primary } => primary,
            Ask::Search => false,
            Ask::Remain => copies.primary.as_ref() == Some(node),
            Ask::Move { from } => copies.primary.as_ref() == Some(from),
        };
        // OpenSearch shows this decider only when it says no.
        if is_primary && self.drained.contains(node) {
            deciders.push(Decider::new("deployment", Some(REFUSAL.to_owned()), ""));
        }
        deciders
    }

    fn enable(&self, uuid: &str, copy: Copy) -> Decider {
        if self.manual {
            return Decider::new(
                "enable",
                None,
                "explicitly ignoring any disabling of allocation due to manual allocation commands via the reroute \
                 API",
            );
        }
        let enable = self.state.enable_of(uuid);
        Decider {
            name: "enable",
            yes: enable.allocates(copy),
            explanation: enable.explain(copy),
        }
    }

    fn same_shard(&self, uuid: &String, shard: usize, copies: &Copies, node: &String) -> Decider {
        let name = self
            .state
            .metadata
            .indices
            .get(uuid)
            .map_or("", |index| index.name.as_str());
        let held = if copies.primary.as_ref() == Some(node) {
            Some("P")
        } else if copies.replicas.contains(node) {
            Some("R")
        } else if copies.search.nodes.contains(node) {
            Some("S")
        } else {
            None
        };
        let refusal = held
            .map(|kind| {
                let state = if self.state.live.contains(node)
                    && (kind == "P"
                        || copies.in_sync.contains(node)
                        || copies.search.started.contains(node))
                {
                    "STARTED"
                } else {
                    "INITIALIZING"
                };
                format!(
                    "a copy of this shard is already allocated to this node [[{name}][{shard}], node[{node}], [{kind}], \
                     s[{state}]]"
                )
            })
            .or_else(|| self.neighbour(copies, node));
        let yes = if self.hosts.is_empty() {
            "this node does not hold a copy of this shard"
        } else {
            "none of the nodes on this host hold a copy of this shard"
        };
        Decider::new("same_shard", refusal, yes)
    }

    /// The refusal of a node on the host of another that holds one of `copies` (ADR 0458).
    fn neighbour(&self, copies: &Copies, node: &String) -> Option<String> {
        let other = neighbour(&self.hosts, copies, node)?;
        let host = self.hosts.get(node)?;
        let kind = if host.parse::<IpAddr>().is_ok() {
            "address"
        } else {
            "name"
        };
        Some(format!(
            "a copy of this shard is already allocated to host {kind} [{host}], on node [{other}], and \
             [{BY_HOST}] is [true] which forbids more than one node on this host from holding a copy of this shard"
        ))
    }

    /// The refusal of a node without the role for the copy, one that only searches or another of the index.
    fn pool(&self, uuid: &str, node: &str, search: bool) -> Option<Decider> {
        let member = self.state.members.get(node)?;
        let (name, refusal) = if search {
            search::misfit(member)?
        } else {
            self.state.metadata.indices.get(uuid)?.misfit(member)?
        };
        Some(Decider::new(name, Some(refusal), ""))
    }

    fn filter(&self, uuid: &String, node: &String) -> Decider {
        let refusal = self
            .state
            .members
            .get(node)
            .filter(|_| self.state.all_run(FILTERS_SINCE))
            .and_then(|member| {
                let index = self
                    .state
                    .metadata
                    .indices
                    .get(uuid)
                    .and_then(|index| index.filters.refusal("index", member));
                self.state
                    .metadata
                    .filters
                    .refusal("cluster", member)
                    .or(index)
            });
        Decider::new(
            "filter",
            refusal,
            "node passes include/exclude/require filters",
        )
    }

    fn disk(&self, uuid: &String, node: &String, ask: Ask<'_>) -> Decider {
        let metadata = &self.state.metadata;
        if metadata
            .indices
            .get(uuid)
            .is_some_and(|index| index.searchable)
        {
            let why = "a shard searched from a snapshot takes no room but in the node's cache";
            return Decider::new("disk_threshold", None, why);
        }
        let thresholds = &metadata.disk;
        let free = self.state.disk.get(node).map_or(0, |disk| disk.free);
        let Some(level) = self.levels.get(node) else {
            let why = if !thresholds.enabled {
                "the disk threshold decider is disabled"
            } else if self.data <= 1 {
                "there is only a single data node present"
            } else {
                "the node has no disk usage information yet"
            };
            return Decider::new("disk_threshold", None, why);
        };
        let disk = self.state.disk.get(node).copied().unwrap_or_default();
        let free_pct = Percent(1_000_000 - disk.used_ppm().min(1_000_000));
        let beyond = |name: &str, mark: Watermark| {
            let setting = format!("cluster.routing.allocation.disk.watermark.{name}");
            match mark {
                Watermark::UsedPpm(ppm) => format!(
                    "the node is above the {name} watermark cluster setting [{setting}={}], using more disk space than \
                     the maximum allowed [{}%], actual free: [{free_pct}%]",
                    shown(mark),
                    Percent(ppm)
                ),
                Watermark::FreeBytes(bytes) => format!(
                    "the node is above the {name} watermark cluster setting [{setting}={}], having less than the \
                     minimum required [{bytes}b] free space, actual free: [{free}b]",
                    shown(mark)
                ),
            }
        };
        let refusal = match ask {
            Ask::Remain => (*level >= Level::High).then(|| {
                let required = match thresholds.high {
                    Watermark::UsedPpm(ppm) => format!("{}%", Percent(1_000_000 - ppm)),
                    Watermark::FreeBytes(bytes) => format!("{bytes}b"),
                };
                format!(
                    "the shard cannot remain on this node because it is above the high watermark cluster setting \
                     [cluster.routing.allocation.disk.watermark.high={}] and there is less than the required \
                     [{required}] free space on node, actual free: [{free_pct}%]",
                    shown(thresholds.high)
                )
            }),
            _ if *level >= Level::High => Some(beyond("high", thresholds.high)),
            Ask::Allocate { primary: true } => None,
            _ if *level >= Level::Low => Some(beyond("low", thresholds.low)),
            _ => None,
        };
        let yes = match (ask, level) {
            (Ask::Remain, _) => {
                format!(
                    "there is enough disk on this node for the shard to remain, free: [{free}b]"
                )
            }
            (_, Level::Low) => {
                "the node is above the low watermark, but less than the high watermark, and this \
                                primary shard has never been allocated before"
                    .to_owned()
            }
            _ => format!(
                "enough disk for shard on node, free: [{free}b], shard size: [0b], free after allocating shard: \
                 [{free}b]"
            ),
        };
        Decider::new("disk_threshold", refusal, yes)
    }

    fn awareness(
        &self,
        uuid: &String,
        copies: &Copies,
        node: &String,
        placing: Placing<'_>,
    ) -> Decider {
        let yes = if self.state.metadata.awareness.attributes.is_empty() {
            "allocation awareness is not enabled, set cluster setting \
             [cluster.routing.allocation.awareness.attributes] to enable it"
        } else {
            "node meets all awareness attribute requirements"
        };
        Decider::new(
            "awareness",
            self.spread.refusal(uuid, copies, node, placing),
            yes,
        )
    }
}

/// Which kind of copy `ask` would put on the node; none when it only stays there.
fn placed(copies: &Copies, ask: Ask<'_>) -> Option<Copy> {
    let primary = match ask {
        Ask::Remain | Ask::Search => return None,
        Ask::Allocate { primary: true } if copies.term == 0 => return Some(Copy::NewPrimary),
        Ask::Allocate { primary } => primary,
        Ask::Move { from } => copies.primary.as_ref() == Some(from),
    };
    Some(if primary {
        Copy::Primary
    } else {
        Copy::Replica
    })
}

/// A share in parts per million, shown as a percentage with up to one decimal.
struct Percent(u64);

impl std::fmt::Display for Percent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let tenths = (self.0 + 500) / 1000;
        write!(f, "{}.{}", tenths / 10, tenths % 10)
    }
}

/// A watermark as a setting shows it: `85%` or `50000000b`.
fn shown(mark: Watermark) -> String {
    match mark {
        Watermark::UsedPpm(ppm) => {
            let text = Percent(ppm).to_string();
            format!("{}%", text.strip_suffix(".0").unwrap_or(&text))
        }
        Watermark::FreeBytes(bytes) => format!("{bytes}b"),
    }
}

#[cfg(test)]
mod tests;
