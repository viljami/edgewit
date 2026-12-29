//! How the copies are spread over the nodes (ADR 0458): OpenSearch's `cluster.routing.allocation.*` settings of the
//! balanced allocator, and of the deciders that say when a copy may move to even out what the nodes hold.
//!
//! Every node allocates by itself, so the numbers are whole: millionths of what the settings say.

use serde::{Deserialize, Serialize};

use super::{ClusterState, Copies};

/// What a copy on the node weighs.
pub const SHARD: &str = "cluster.routing.allocation.balance.shard";
/// What a copy of the same index adds.
pub const INDEX: &str = "cluster.routing.allocation.balance.index";
/// How much heavier than another a node must be for a copy to move.
pub const THRESHOLD: &str = "cluster.routing.allocation.balance.threshold";
/// Whether the primaries of each index are spread evenly.
pub const PRIMARIES_OF_INDEX: &str = "cluster.routing.allocation.balance.prefer_primary";
/// Whether all primaries are spread evenly by moving them.
pub const PRIMARIES: &str = "cluster.routing.allocation.rebalance.primary.enable";
/// How far above the average the primaries of a node may be before one moves, as a share.
pub const BUFFER: &str = "cluster.routing.allocation.rebalance.primary.buffer";
/// What a node weighs more for a new copy when it holds its share of all primaries.
pub const PENALTY: &str = "cluster.routing.allocation.primary_constraint.threshold";
/// When copies may move to even out what the nodes hold.
pub const ALLOW: &str = "cluster.routing.allocation.allow_rebalance";
/// How many copies may move at a time for that.
pub const AT_ONCE: &str = "cluster.routing.allocation.cluster_concurrent_rebalance";
/// Which copy leaves a node first that may not keep it.
pub const FIRST: &str = "cluster.routing.allocation.shard_movement_strategy";
/// The older setting that is [`First::Primary`] when true.
pub const PRIMARY_FIRST: &str = "cluster.routing.allocation.move.primary_first";
/// Whether two nodes on one host may not both hold a copy of a shard.
pub const BY_HOST: &str = "cluster.routing.allocation.same_shard.host";

/// The first version that applies them. Until every member does, the nodes allocate as before.
pub const SINCE: (u64, u64) = (30, 2);

/// One, in millionths.
pub const ONE: u64 = 1_000_000;

/// The most a setting counts for, so that no sum of weights grows past what fits.
const MOST: u64 = 1_000_000_000 * ONE;

/// The values of [`ALLOW`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Allow {
    /// Even while shards miss copies or a primary.
    Always,
    IndicesPrimariesActive,
    #[default]
    IndicesAllActive,
}

impl Allow {
    /// The value `text` names, in any case.
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "always" => Some(Self::Always),
            "indices_primaries_active" | "indicesprimariesactive" => {
                Some(Self::IndicesPrimariesActive)
            }
            "indices_all_active" | "indicesallactive" => Some(Self::IndicesAllActive),
            _ => None,
        }
    }

    /// As OpenSearch writes it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::IndicesPrimariesActive => "indices_primaries_active",
            Self::IndicesAllActive => "indices_all_active",
        }
    }
}

/// The values of [`FIRST`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum First {
    /// Edgewit moves a replica first, which interrupts no writes.
    #[default]
    NoPreference,
    Primary,
    Replica,
}

impl First {
    /// The value `text` names, in any case.
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "no_preference" => Some(Self::NoPreference),
            "primary_first" => Some(Self::Primary),
            "replica_first" => Some(Self::Replica),
            _ => None,
        }
    }
}

/// Which primaries are spread evenly, apart from the copies as a whole.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Primaries {
    /// Those of each index: [`PRIMARIES_OF_INDEX`].
    #[serde(default)]
    pub of_index: bool,
    /// All of them: [`PRIMARIES`].
    #[serde(default)]
    pub all: bool,
}

/// What the cluster settings say about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Balancing {
    /// [`SHARD`], [`INDEX`], [`THRESHOLD`] and [`BUFFER`] in millionths.
    pub shard: u64,
    pub index: u64,
    pub threshold: u64,
    pub buffer: u64,
    pub primaries: Primaries,
    /// [`PENALTY`].
    pub penalty: u64,
    pub allow: Allow,
    /// [`AT_ONCE`]; no limit when below 0.
    pub at_once: i32,
    pub first: First,
    pub by_host: bool,
}

/// OpenSearch's defaults.
impl Default for Balancing {
    fn default() -> Self {
        Self {
            shard: 450_000,
            index: 550_000,
            threshold: ONE,
            buffer: 100_000,
            primaries: Primaries::default(),
            penalty: 10,
            allow: Allow::default(),
            at_once: 2,
            first: First::default(),
            by_host: false,
        }
    }
}

impl Balancing {
    /// What the settings say, each read with `value`; one that is unset or cannot be read is OpenSearch's default.
    pub fn from_settings(value: impl Fn(&str) -> Option<String>) -> Self {
        let default = Self::default();
        let share = |name, unset| {
            value(name)
                .and_then(|text| millionths(&text))
                .unwrap_or(unset)
        };
        let is_on = |name| value(name).is_some_and(|text| text == "true");
        let first = value(FIRST).and_then(|text| First::read(&text));
        Self {
            shard: share(SHARD, default.shard),
            index: share(INDEX, default.index),
            threshold: share(THRESHOLD, default.threshold),
            buffer: share(BUFFER, default.buffer),
            primaries: Primaries {
                of_index: is_on(PRIMARIES_OF_INDEX),
                all: is_on(PRIMARIES),
            },
            penalty: value(PENALTY)
                .and_then(|text| text.parse().ok())
                .unwrap_or(default.penalty),
            allow: value(ALLOW)
                .and_then(|text| Allow::read(&text))
                .unwrap_or_default(),
            at_once: value(AT_ONCE)
                .and_then(|text| text.parse().ok())
                .unwrap_or(default.at_once),
            first: match first.unwrap_or_default() {
                First::NoPreference if is_on(PRIMARY_FIRST) => First::Primary,
                first => first,
            },
            by_host: is_on(BY_HOST),
        }
    }

    /// Whether they are the defaults.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether another copy may move while `moving` do.
    #[must_use]
    pub fn has_room(&self, moving: usize) -> bool {
        usize::try_from(self.at_once).map_or(true, |most| moving < most)
    }
}

/// Why no copy moves to even out what the nodes hold, as one of OpenSearch's deciders says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waits {
    pub decider: &'static str,
    /// Whether it is only a matter of the moves that go on.
    pub throttled: bool,
    pub why: String,
}

impl ClusterState {
    /// Whether every member applies the settings.
    #[must_use]
    pub fn has_balancing(&self) -> bool {
        self.all_have(SINCE)
    }

    /// What the settings say; until every member applies them, what the nodes did before: one move at a time.
    #[must_use]
    pub fn balancing(&self) -> Balancing {
        if self.has_balancing() {
            return self.metadata.balancing;
        }
        Balancing {
            at_once: 1,
            ..Balancing::default()
        }
    }

    /// How many copies are moving to another node.
    #[must_use]
    pub fn moving(&self) -> usize {
        let copies = self.allocation.values().flatten();
        copies.filter(|copies| copies.moving.is_some()).count()
    }

    /// Whether all of `copies`, a shard's of index `uuid`, are where they should be and answer; one that moves does.
    #[must_use]
    pub fn is_active(&self, uuid: &str, copies: &Copies) -> bool {
        self.missing(uuid, copies).is_none()
    }

    /// Whether `copies` lacks one (`unassigned`), or one is still being copied (`inactive`).
    fn missing(&self, uuid: &str, copies: &Copies) -> Option<&'static str> {
        let index = self.metadata.indices.get(uuid);
        if index.is_some_and(|index| index.search.only) {
            return None;
        }
        let wanted = index.map_or(0, |index| {
            usize::try_from(index.replicas).unwrap_or(usize::MAX)
        });
        let to = copies.moving.as_ref().map(|moving| &moving.to);
        let replicas = || copies.replicas.iter().filter(|node| Some(*node) != to);
        let live = |node: &String| self.live.contains(node);
        if !copies.primary.as_ref().is_some_and(live)
            || replicas().filter(|node| live(node)).count() < wanted
        {
            return Some("unassigned");
        }
        let complete = replicas().all(|node| copies.in_sync.contains(node));
        (!complete).then_some("inactive")
    }

    /// Why no copy may start to move only to even out what the nodes hold.
    #[must_use]
    pub fn waits(&self) -> Option<Waits> {
        let balancing = self.balancing();
        let shards = self.allocation.iter();
        let copies = || {
            shards
                .clone()
                .flat_map(|(uuid, shards)| shards.iter().map(move |c| (uuid, c)))
        };
        let (kind, found) = match balancing.allow {
            Allow::Always => ("", None),
            Allow::IndicesPrimariesActive => {
                let live = |node: &String| self.live.contains(node);
                let only = |uuid| {
                    self.metadata
                        .indices
                        .get(uuid)
                        .is_some_and(|i| i.search.only)
                };
                let lost = copies().any(|(uuid, copies)| {
                    !only(uuid) && !copies.primary.as_ref().is_some_and(live)
                });
                ("primary ", lost.then_some("unassigned"))
            }
            Allow::IndicesAllActive => {
                let missing: Vec<_> = copies()
                    .filter_map(|(uuid, copies)| self.missing(uuid, copies))
                    .collect();
                let lacks = missing.contains(&"unassigned").then_some("unassigned");
                ("", lacks.or(missing.first().copied()))
            }
        };
        if let Some(which) = found {
            let allow = balancing.allow.name();
            return Some(Waits {
                decider: "cluster_rebalance",
                throttled: false,
                why: format!(
                    "the cluster has {which} {kind}shards and cluster setting [{ALLOW}] is set to [{allow}]"
                ),
            });
        }
        let moving = self.moving();
        (!balancing.has_room(moving)).then(|| Waits {
            decider: "concurrent_rebalance",
            throttled: true,
            why: format!(
                "reached the limit of concurrently rebalancing shards [{moving}], cluster setting [{AT_ONCE}={}]",
                balancing.at_once
            ),
        })
    }
}

/// The number `text` says, at least 0, in millionths: digits past the sixth do not count.
#[must_use]
pub fn millionths(text: &str) -> Option<u64> {
    let number: f64 = text.trim().parse().ok()?;
    if number.is_nan() || number < 0.0 {
        return None;
    }
    let whole = format!("{:.0}", number * 1e6);
    Some(whole.parse::<u64>().unwrap_or(MOST).min(MOST))
}

#[cfg(test)]
mod tests;
