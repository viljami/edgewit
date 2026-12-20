//! Shard allocation awareness (ADR 0058), as OpenSearch's awareness decider: copies of a shard spread over the
//! values of `cluster.routing.allocation.awareness.attributes` (a zone, a rack), at most `ceil(copies / values)`
//! on nodes of one value. With `cluster.routing.allocation.awareness.force.<attribute>.values`, the listed values
//! count even when no node has them, so a zone that is down keeps its replicas unassigned instead of crowding them
//! into the zones that are left.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{ClusterState, Copies};

/// The prefix of the awareness cluster settings.
pub const PREFIX: &str = "cluster.routing.allocation.awareness.";

/// The version that applies awareness.
const SINCE: (u64, u64) = (3, 19);

/// The awareness the cluster settings set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Awareness {
    /// `awareness.attributes`: the `node.attr.*` names copies spread over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<String>,
    /// `awareness.force.<attribute>.values`: the values each attribute counts as having, by attribute.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub force: BTreeMap<String, Vec<String>>,
}

impl Awareness {
    /// The awareness `settings` set, each `cluster.routing.allocation.awareness.*` name to its value as text: a
    /// comma-separated list or a JSON array.
    #[must_use]
    pub fn from_settings<'a>(settings: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut awareness = Self::default();
        for (key, value) in settings {
            match key.strip_prefix(PREFIX) {
                Some("attributes") => awareness.attributes = list(value),
                Some(rest) => {
                    let Some(attribute) = rest
                        .strip_prefix("force.")
                        .and_then(|rest| rest.strip_suffix(".values"))
                        .filter(|attribute| !attribute.is_empty())
                    else {
                        continue;
                    };
                    let values = list(value);
                    if !values.is_empty() {
                        awareness.force.insert(attribute.to_owned(), values);
                    }
                }
                None => {}
            }
        }
        awareness
    }

    /// Whether no attribute is set: awareness is off.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.attributes.is_empty() && self.force.is_empty()
    }
}

/// Whether `name` is an awareness cluster setting: `awareness.attributes` or `awareness.force.<attribute>.values`.
#[must_use]
pub fn is_setting(name: &str) -> bool {
    match name.strip_prefix(PREFIX) {
        Some("attributes") => true,
        Some(rest) => rest
            .strip_prefix("force.")
            .and_then(|rest| rest.strip_suffix(".values"))
            .is_some_and(|attribute| !attribute.is_empty()),
        None => false,
    }
}

/// A list setting's values: a JSON array of strings, or comma-separated text; blanks dropped.
fn list(text: &str) -> Vec<String> {
    let items: Vec<String> =
        serde_json::from_str(text).unwrap_or_else(|_| text.split(',').map(str::to_owned).collect());
    items
        .iter()
        .map(|item| item.trim())
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Which copy of a shard the awareness check is about.
#[derive(Debug, Clone, Copy)]
pub enum Placing<'a> {
    /// A new copy, on a node that does not hold one.
    New,
    /// The copy already on the node, staying.
    Stays,
    /// The copy on this node, moving to the node.
    From(&'a String),
}

/// What allocation needs to apply awareness: for each attribute, the value of each node that may hold copies, and
/// how many values copies spread over; and how many copies each index's shards have.
#[derive(Debug, Default)]
pub struct Spread {
    names: Vec<String>,
    attributes: Vec<(String, BTreeMap<String, String>, usize)>,
    copies: BTreeMap<String, usize>,
}

impl Spread {
    /// The spread over `nodes`, the live data nodes, of those the cluster filters allow; none before every member
    /// runs 3.19.
    #[must_use]
    pub fn new<'a>(state: &ClusterState, nodes: impl IntoIterator<Item = &'a String>) -> Self {
        let awareness = &state.metadata.awareness;
        if awareness.attributes.is_empty() || !state.all_run(SINCE) {
            return Self::default();
        }
        let members: Vec<_> = nodes
            .into_iter()
            .filter_map(|node| state.members.get(node))
            .filter(|member| state.metadata.filters.allows(member))
            .collect();
        let attributes = awareness
            .attributes
            .iter()
            .map(|attribute| {
                let values: BTreeMap<String, String> = members
                    .iter()
                    .filter_map(|member| {
                        let value = member.attributes.get(attribute)?;
                        Some((member.id.clone(), value.clone()))
                    })
                    .collect();
                let mut distinct: BTreeSet<&String> = values.values().collect();
                distinct.extend(awareness.force.get(attribute).into_iter().flatten());
                let count = distinct.len();
                (attribute.clone(), values, count)
            })
            .collect();
        let copies = state
            .metadata
            .indices
            .iter()
            .map(|(uuid, index)| {
                let replicas = usize::try_from(index.replicas).unwrap_or(usize::MAX);
                (uuid.clone(), replicas.saturating_add(1))
            })
            .collect();
        Self {
            names: awareness.attributes.clone(),
            attributes,
            copies,
        }
    }

    /// Whether a copy of index `uuid`'s shard `copies` may be on `node`: [`Spread::refusal`] finds no reason
    /// against it.
    #[must_use]
    pub fn allows(
        &self,
        uuid: &String,
        copies: &Copies,
        node: &String,
        placing: Placing<'_>,
    ) -> bool {
        self.refusal(uuid, copies, node, placing).is_none()
    }

    /// Why a copy of index `uuid`'s shard `copies` may not be on `node`, as OpenSearch's awareness decider says it:
    /// `node` lacks an attribute, or its value holds more than its share, counting a copy `placing` adds. Copies on
    /// nodes that are not live, and the one a move leaves, do not count, as OpenSearch counts started and
    /// initializing copies.
    #[must_use]
    pub fn refusal(
        &self,
        uuid: &String,
        copies: &Copies,
        node: &String,
        placing: Placing<'_>,
    ) -> Option<String> {
        let (adding, leaving) = match placing {
            Placing::New => (true, None),
            Placing::Stays => (false, None),
            Placing::From(from) => (true, Some(from)),
        };
        let total = self.copies.get(uuid).copied().unwrap_or(1);
        let moving = copies.moving.as_ref().map(|moving| &moving.from);
        self.attributes
            .iter()
            .find_map(|(attribute, values, count)| {
                let Some(value) = values.get(node) else {
                    return Some(format!(
                        "node does not contain the awareness attribute [{attribute}]; required attributes cluster \
                         setting [{PREFIX}attributes={}]",
                        self.names.join(",")
                    ));
                };
                let here = copies
                    .primary
                    .iter()
                    .chain(&copies.replicas)
                    .filter(|other| Some(*other) != leaving && Some(*other) != moving)
                    .filter(|other| values.get(*other) == Some(value))
                    .count()
                    + usize::from(adding);
                let most = total.div_ceil(*count);
                (here > most).then(|| {
                    format!(
                        "there are too many copies of the shard allocated to nodes with attribute [{attribute}], there \
                         are [{total}] total configured shard copies for this shard id and [{count}] total attribute \
                         values, expected the allocated shard count per attribute [{here}] to be less than or equal \
                         to the upper bound of the required number of shards per attribute [{most}]"
                    )
                })
            })
    }
}

#[cfg(test)]
mod tests;
