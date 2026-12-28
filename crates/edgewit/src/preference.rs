//! The `preference` of a search (ADR 0024): which shards it reads (`_shards:`) and which copy of each, as OpenSearch
//! lists them. Without one, a cluster spreads searches over each shard's primary and in-sync replicas in turn; a
//! single node holds primaries only, so only `_shards:` changes anything there.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/search-shard-routing/>

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::atomic::{AtomicUsize, Ordering},
};

use edgewit_core::{
    alias::routing::Routes, catalog::IndexMeta, engine::Engine, error::IndexError, search::Target,
};

use crate::{params, search::shard_count};

/// What a search's `preference` asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preference {
    /// `_shards:<n>[,<n>…]`: the only shards searched.
    pub shards: Option<Vec<u32>>,
    pub copy: Pick,
    /// The search's custom `routing` values, comma-separated: only their shards are searched (ADR 0097), so none when
    /// it names no value.
    pub routing: Option<String>,
}

/// The shards of each index a search reads: those `preference=_shards:` names, and of those the ones its custom
/// `routing` values reach (ADR 0097), which depend on the index's shard count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Only {
    /// Only the first of the shards of each index that the rest keeps.
    pub first: bool,
    pub numbers: Option<Vec<u32>>,
    pub routing: Option<String>,
}

impl Only {
    /// Whether shard `number` of `meta` is read, in a search that `routes` lead.
    #[must_use]
    pub fn keeps(&self, routes: &Routes, meta: &IndexMeta, number: u32) -> bool {
        self.numbers
            .as_ref()
            .is_none_or(|numbers| numbers.contains(&number))
            && routes.reach(meta, number)
    }

    /// Where the routing of a search of `expr`, and that of its aliases, leads.
    #[must_use]
    pub fn routes(&self, engine: &Engine, expr: &str) -> Routes {
        engine.catalog().routes(expr, self.routing.as_deref())
    }

    /// `targets`, the shards of `expr`, without those this and the routing of its aliases leave out.
    #[must_use]
    pub fn keep(&self, engine: &Engine, expr: &str, mut targets: Vec<Target>) -> Vec<Target> {
        let routes = self.routes(engine, expr);
        targets.retain(|(meta, shard)| self.keeps(&routes, meta, shard.number()));
        targets
    }

    /// [`Only::keep`] for a search, which may read only so many shards ([`shard_count`]).
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for more.
    pub fn searched(
        &self,
        engine: &Engine,
        expr: &str,
        targets: Vec<Target>,
    ) -> Result<Vec<Target>, IndexError> {
        let targets = self.keep(engine, expr, targets);
        shard_count::check(targets.len())?;
        Ok(targets)
    }
}

/// Which copy of a shard a search reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Pick {
    /// Each copy in turn.
    #[default]
    Any,
    Primary,
    PrimaryFirst,
    Replica,
    ReplicaFirst,
    /// One that only searches (ADR 0144).
    Search,
    /// The coordinating node's own copy when it has one.
    Local,
    OnlyNodes(Vec<String>),
    PreferNodes(Vec<String>),
    /// The same copy for the same string, while the copies stay the same.
    Custom(String),
}

/// One copy a search could read: its node id, and whether it is the primary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate<'a> {
    pub node: &'a str,
    pub primary: bool,
    /// It only searches (ADR 0144).
    pub search: bool,
}

/// The turn of the next search without a preference.
static TURN: AtomicUsize = AtomicUsize::new(0);

impl Preference {
    /// The last `preference` parameter.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a shard number that is not one, or an unknown `_` preference.
    pub fn parse(query: &[(String, String)]) -> Result<Self, IndexError> {
        let routing = params::last(query, "routing").map(str::to_owned);
        let Some(value) = params::last(query, "preference") else {
            return Ok(Self {
                routing,
                ..Self::default()
            });
        };
        let (shards, rest) = match value.strip_prefix("_shards:") {
            Some(list) => {
                let (list, rest) = list.split_once('|').unwrap_or((list, ""));
                (Some(shard_numbers(list)?), rest)
            }
            None => (None, value),
        };
        Ok(Self {
            shards,
            copy: Pick::parse(rest)?,
            routing,
        })
    }

    /// The shards the search reads.
    #[must_use]
    pub fn only(&self) -> Only {
        Only {
            first: false,
            numbers: self.shards.clone(),
            routing: self.routing.clone(),
        }
    }

    /// A number that picks the copies of one search without a preference: each search starts at the next copy.
    #[must_use]
    pub fn turn() -> usize {
        TURN.fetch_add(1, Ordering::Relaxed)
    }
}

/// A number for the string `value` and a shard.
fn hash(value: &str, shard: u32) -> u32 {
    let mut hasher = DefaultHasher::new();
    (value, shard).hash(&mut hasher);
    u32::try_from(hasher.finish() & 0xFFFF_FFFF).unwrap_or(0)
}

fn shard_numbers(list: &str) -> Result<Vec<u32>, IndexError> {
    list.split(',')
        .map(|number| {
            number.parse().map_err(|_| {
                IndexError::illegal_argument(format!(
                    "Failed to parse int parameter [preference] with value [{number}]"
                ))
            })
        })
        .collect()
}

fn nodes(list: &str) -> Vec<String> {
    list.split(',')
        .filter(|node| !node.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Pick {
    fn parse(value: &str) -> Result<Self, IndexError> {
        if value.is_empty() {
            return Ok(Self::Any);
        }
        if !value.starts_with('_') {
            return Ok(Self::Custom(value.to_owned()));
        }
        let (kind, list) = value.split_once(':').unwrap_or((value, ""));
        match kind {
            "_primary" => Ok(Self::Primary),
            "_primary_first" => Ok(Self::PrimaryFirst),
            "_replica" => Ok(Self::Replica),
            "_replica_first" => Ok(Self::ReplicaFirst),
            "_search_replica" => Ok(Self::Search),
            "_local" => Ok(Self::Local),
            "_only_local" => Ok(Self::OnlyNodes(Vec::new())),
            "_only_nodes" => Ok(Self::OnlyNodes(nodes(list))),
            "_prefer_nodes" => Ok(Self::PreferNodes(nodes(list))),
            _ => Err(IndexError::illegal_argument(format!(
                "no Preference for [{kind}]"
            ))),
        }
    }

    /// Where a search on `turn` falls among the copies of shard `shard` laid side by side, from 0 to 1: the same place
    /// for the same string, else places that fill the copies evenly.
    #[must_use]
    pub fn point(&self, shard: u32, turn: usize) -> f64 {
        /// The fraction of the golden ratio: its multiples stay apart.
        const STEP: u32 = 0x9E37_79B9;
        let place = match self {
            Self::Custom(value) => hash(value, shard),
            _ => u32::try_from(turn & 0xFFFF_FFFF)
                .unwrap_or(0)
                .wrapping_add(shard)
                .wrapping_mul(STEP),
        };
        f64::from(place) / (f64::from(u32::MAX) + 1.0)
    }

    /// The copy of shard `shard` to read among `candidates` (the live copies that answer), for a search
    /// coordinated by node `local` on `turn`; `None` when this preference leaves none.
    #[must_use]
    pub fn pick<'a>(
        &self,
        candidates: &[Candidate<'a>],
        local: &str,
        shard: u32,
        turn: usize,
    ) -> Option<Candidate<'a>> {
        let among = |keep: &dyn Fn(&Candidate<'a>) -> bool, at: usize| {
            let kept: Vec<Candidate<'a>> = candidates.iter().copied().filter(keep).collect();
            (!kept.is_empty()).then(|| kept[at % kept.len()])
        };
        let at = turn.wrapping_add(shard as usize);
        match self {
            Self::Any => among(&|_| true, at),
            Self::Primary => among(&|copy| copy.primary, 0),
            Self::Replica => among(&|copy| !copy.primary, at),
            Self::Search => among(&|copy| copy.search, at),
            Self::PrimaryFirst => among(&|copy| copy.primary, 0).or_else(|| among(&|_| true, at)),
            Self::ReplicaFirst => among(&|copy| !copy.primary, at).or_else(|| among(&|_| true, at)),
            Self::Local => among(&|copy| copy.node == local, 0).or_else(|| among(&|_| true, at)),
            Self::OnlyNodes(only) if only.is_empty() => among(&|copy| copy.node == local, 0),
            Self::OnlyNodes(only) => among(&|copy| only.iter().any(|node| node == copy.node), at),
            Self::PreferNodes(preferred) => {
                among(&|copy| preferred.iter().any(|node| node == copy.node), at)
                    .or_else(|| among(&|_| true, at))
            }
            Self::Custom(value) => among(&|_| true, hash(value, shard) as usize),
        }
    }
}

#[cfg(test)]
mod tests;
