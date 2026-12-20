//! The explanation of one copy, in OpenSearch's shape: `ClusterAllocationExplanation` with its allocate, move or
//! rebalance decision and the decision of every live data node.

use std::collections::BTreeMap;

use edgewit_cluster::{
    ClusterState, Member,
    state::{
        Copies,
        explain::{Ask, Decider, Deciders},
    },
};
use serde_json::{Map, Value, json};

use super::Target;

/// The explanation of `target` in `state`; `created` is when its index was created, in milliseconds.
pub fn explanation(
    state: &ClusterState,
    target: &Target,
    include_yes: bool,
    created: u64,
) -> Value {
    let index = &state.metadata.indices[&target.uuid];
    let copies = state
        .allocation
        .get(&target.uuid)
        .and_then(|shards| shards.get(target.shard))
        .cloned()
        .unwrap_or_default();
    let mut body = Map::new();
    body.insert("index".to_owned(), json!(index.name));
    body.insert("shard".to_owned(), json!(target.shard));
    body.insert("primary".to_owned(), json!(target.primary));
    let explainer = Explainer {
        state,
        target,
        copies: &copies,
        deciders: Deciders::new(state),
        ranks: ranks(state),
        include_yes,
    };
    let live = target
        .node
        .as_ref()
        .filter(|node| state.live.contains(*node));
    let Some(node) = live else {
        body.insert("current_state".to_owned(), json!("unassigned"));
        explainer.unassigned(&mut body, created);
        return Value::Object(body);
    };
    let moving = copies.moving.as_ref();
    let initializing = !target.primary && !copies.in_sync.contains(node);
    let relocating = moving.filter(|moving| moving.from == *node);
    let current = if relocating.is_some() {
        "relocating"
    } else if initializing {
        "initializing"
    } else {
        "started"
    };
    body.insert("current_state".to_owned(), json!(current));
    let mut current_node = member_fields(state.members.get(node), node, true);
    if current == "started" {
        current_node.insert("weight_ranking".to_owned(), json!(explainer.rank(node)));
    }
    body.insert("current_node".to_owned(), Value::Object(current_node));
    let name = |id: &String| {
        state
            .members
            .get(id)
            .map_or(id.clone(), |member| member.name.clone())
    };
    if let Some(moving) = relocating {
        body.insert(
            "explanation".to_owned(),
            json!(format!(
                "the shard is in the process of relocating from node [{}] to node [{}], wait until relocation has \
                 completed",
                name(&moving.from),
                name(&moving.to)
            )),
        );
    } else if initializing {
        body.insert(
            "explanation".to_owned(),
            json!(format!(
                "the shard is in the process of initializing on node [{}], wait until initialization has completed",
                name(node)
            )),
        );
    } else {
        explainer.started(&mut body, node);
    }
    Value::Object(body)
}

/// The rank of each live data node by how many copies it holds, fewest first, from 1.
fn ranks(state: &ClusterState) -> BTreeMap<String, usize> {
    let mut load: BTreeMap<&String, usize> = state
        .members
        .values()
        .filter(|member| member.is_data() && state.live.contains(&member.id))
        .map(|member| (&member.id, 0))
        .collect();
    for node in state
        .allocation
        .values()
        .flatten()
        .flat_map(|copies| copies.primary.iter().chain(&copies.replicas))
    {
        if let Some(count) = load.get_mut(node) {
            *count += 1;
        }
    }
    let mut order: Vec<(&String, usize)> = load.into_iter().collect();
    order.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(b.0)));
    order
        .into_iter()
        .zip(1..)
        .map(|((node, _), rank)| (node.clone(), rank))
        .collect()
}

/// A node as OpenSearch's `discoveryNodeToXContent` writes it: `id`, `name`, … inside its own object, `node_id`,
/// `node_name`, … in a node decision.
fn member_fields(member: Option<&Member>, id: &str, own: bool) -> Map<String, Value> {
    let (name, transport, attributes) = member.map_or((id, "", None), |member| {
        (
            member.name.as_str(),
            member.transport.as_str(),
            Some(&member.attributes),
        )
    });
    let mut fields = Map::new();
    let key = |field: &str| {
        if own {
            field.to_owned()
        } else {
            format!("node_{field}")
        }
    };
    fields.insert(key("id"), json!(id));
    fields.insert(key("name"), json!(name));
    fields.insert("transport_address".to_owned(), json!(transport));
    let attributes = attributes.cloned().unwrap_or_default();
    if !own || !attributes.is_empty() {
        fields.insert(key("attributes"), json!(attributes));
    }
    fields
}

/// What explaining one copy needs.
struct Explainer<'a> {
    state: &'a ClusterState,
    target: &'a Target,
    copies: &'a Copies,
    deciders: Deciders<'a>,
    ranks: BTreeMap<String, usize>,
    include_yes: bool,
}

impl Explainer<'_> {
    fn rank(&self, node: &String) -> usize {
        self.ranks.get(node).copied().unwrap_or(0)
    }

    fn decide(&self, node: &String, ask: Ask<'_>) -> Vec<Decider> {
        self.deciders
            .decide(&self.target.uuid, self.target.shard, self.copies, node, ask)
    }

    /// The deciders as OpenSearch lists them: those that say no, or all with `include_yes_decisions`.
    fn shown(&self, deciders: &[Decider]) -> Value {
        Value::Array(
            deciders
                .iter()
                .filter(|decider| self.include_yes || !decider.yes)
                .map(|decider| {
                    json!({
                        "decider": decider.name,
                        "decision": if decider.yes { "YES" } else { "NO" },
                        "explanation": decider.explanation,
                    })
                })
                .collect(),
        )
    }

    /// Each live data node's decision on `ask`, but `except`; `improves` says whether a node that may take the copy
    /// also betters the balance (else `worse_balance`). Nodes that may come first, then by rank. Whether one may.
    fn nodes(
        &self,
        ask: Ask<'_>,
        except: Option<&String>,
        improves: &dyn Fn(&String) -> bool,
    ) -> (Value, bool) {
        let mut rows: Vec<(u8, usize, Value)> = Vec::new();
        for node in self.ranks.keys().filter(|node| Some(*node) != except) {
            let deciders = self.decide(node, ask);
            let allowed = deciders.iter().all(|decider| decider.yes);
            let (order, decision) = match (allowed, improves(node)) {
                (true, true) => (0, "yes"),
                (true, false) => (1, "worse_balance"),
                (false, _) => (2, "no"),
            };
            let mut row = member_fields(self.state.members.get(node), node, false);
            row.insert("node_decision".to_owned(), json!(decision));
            row.insert("weight_ranking".to_owned(), json!(self.rank(node)));
            let shown = self.shown(&deciders);
            if shown.as_array().is_some_and(|shown| !shown.is_empty()) {
                row.insert("deciders".to_owned(), shown);
            }
            rows.push((order, self.rank(node), Value::Object(row)));
        }
        rows.sort_by_key(|(order, rank, _)| (*order, *rank));
        let any = rows.first().is_some_and(|(order, ..)| *order == 0);
        (
            Value::Array(rows.into_iter().map(|(.., row)| row).collect()),
            any,
        )
    }

    fn unassigned(&self, body: &mut Map<String, Value>, created: u64) {
        let state = self.state;
        let left = self
            .target
            .node
            .as_ref()
            .and_then(|node| state.left.get(node).map(|at| (node, *at)));
        let mut info = Map::new();
        if let Some((node, at)) = left {
            info.insert("reason".to_owned(), json!("NODE_LEFT"));
            info.insert("at".to_owned(), json!(time(at)));
            info.insert("details".to_owned(), json!(format!("node_left [{node}]")));
        } else {
            info.insert("reason".to_owned(), json!("INDEX_CREATED"));
            info.insert("at".to_owned(), json!(time(created)));
        }
        let primary = self.target.primary;
        let (nodes, any) = self.nodes(Ask::Allocate { primary }, None, &|_| true);
        let delayed_ms = state.metadata.indices[&self.target.uuid].delayed_ms;
        let remaining = left
            .filter(|_| !primary)
            .map(|(_, at)| at.saturating_add(delayed_ms).saturating_sub(state.clock))
            .filter(|remaining| *remaining > 0);
        let (decision, explanation) = if primary && self.target.node.is_some() {
            (
                "no_valid_shard_copy",
                "cannot allocate because a previous copy of the primary shard existed but can no longer be found on \
                 the nodes in the cluster"
                    .to_owned(),
            )
        } else if let Some(remaining) = remaining {
            let despite = if any {
                ", despite being allowed to allocate the shard to at least one other node"
            } else {
                ""
            };
            (
                "allocation_delayed",
                format!(
                    "cannot allocate because the cluster is still waiting {} for the departed node holding a replica \
                     to rejoin{despite}",
                    duration(remaining)
                ),
            )
        } else if any {
            ("yes", "can allocate the shard".to_owned())
        } else {
            (
                "no",
                "cannot allocate because allocation is not permitted to any of the nodes"
                    .to_owned(),
            )
        };
        let status = if decision == "no" { "no" } else { "no_attempt" };
        info.insert("last_allocation_status".to_owned(), json!(status));
        body.insert("unassigned_info".to_owned(), Value::Object(info));
        body.insert("can_allocate".to_owned(), json!(decision));
        body.insert("allocate_explanation".to_owned(), json!(explanation));
        if let Some(remaining) = remaining {
            body.insert("configured_delay_in_millis".to_owned(), json!(delayed_ms));
            body.insert("remaining_delay_in_millis".to_owned(), json!(remaining));
        }
        body.insert("node_allocation_decisions".to_owned(), nodes);
    }

    fn started(&self, body: &mut Map<String, Value>, node: &String) {
        let remain = self.decide(node, Ask::Remain);
        let stays = remain.iter().all(|decider| decider.yes);
        body.insert(
            "can_remain_on_current_node".to_owned(),
            json!(if stays { "yes" } else { "no" }),
        );
        let ask = Ask::Move { from: node };
        if !stays {
            let refused: Vec<Decider> = remain.into_iter().filter(|decider| !decider.yes).collect();
            body.insert("can_remain_decisions".to_owned(), self.shown(&refused));
            let (nodes, any) = self.nodes(ask, Some(node), &|_| true);
            body.insert(
                "can_move_to_other_node".to_owned(),
                json!(if any { "yes" } else { "no" }),
            );
            let explanation = if any {
                "shard cannot remain on this node and is force-moved to another node"
            } else {
                "cannot move shard to another node, even though it is not allowed to remain on its current node"
            };
            body.insert("move_explanation".to_owned(), json!(explanation));
            body.insert("node_allocation_decisions".to_owned(), nodes);
            return;
        }
        let load = |id: &String| {
            self.state
                .allocation
                .values()
                .flatten()
                .flat_map(|copies| copies.primary.iter().chain(&copies.replicas))
                .filter(|held| *held == id)
                .count()
        };
        let here = load(node);
        let improves = |other: &String| load(other) + 2 <= here;
        let (nodes, any) = self.nodes(ask, Some(node), &improves);
        let unsettled = unsettled(self.state);
        let settled = unsettled.is_none();
        body.insert(
            "can_rebalance_cluster".to_owned(),
            json!(if settled { "yes" } else { "no" }),
        );
        if let Some(which) = unsettled {
            body.insert(
                "can_rebalance_cluster_decisions".to_owned(),
                json!([{
                    "decider": "cluster_rebalance",
                    "decision": "NO",
                    "explanation": format!(
                        "the cluster has {which} shards and cluster setting \
                         [cluster.routing.allocation.allow_rebalance] is set to [indices_all_active]"
                    ),
                }]),
            );
        }
        let (decision, explanation) = match (settled, any) {
            (true, true) => ("yes", "can rebalance shard".to_owned()),
            (true, false) => (
                "no",
                "cannot rebalance as no target node exists that can both allocate this shard and improve the \
                 cluster balance"
                    .to_owned(),
            ),
            (false, _) => {
                let even = nodes
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|row| row["node_decision"] != "no"));
                let tail = if even {
                    ", even though there is at least one node on which the shard can be allocated"
                } else {
                    ""
                };
                ("no", format!("rebalancing is not allowed{tail}"))
            }
        };
        body.insert("can_rebalance_to_other_node".to_owned(), json!(decision));
        body.insert("rebalance_explanation".to_owned(), json!(explanation));
        body.insert("node_allocation_decisions".to_owned(), nodes);
    }
}

/// Why count balancing waits (ADR 0024), as OpenSearch's `cluster_rebalance` decider says it: a shard misses a
/// copy (`unassigned`), or a copy is moving or being copied (`inactive`); none when every copy is in sync.
fn unsettled(state: &ClusterState) -> Option<&'static str> {
    let mut inactive = false;
    for (uuid, shards) in &state.allocation {
        let wanted = state.metadata.indices.get(uuid).map_or(0, |index| {
            usize::try_from(index.replicas).unwrap_or(usize::MAX)
        });
        for copies in shards {
            let live = |node: &String| state.live.contains(node);
            if !copies.primary.as_ref().is_some_and(live)
                || copies.replicas.iter().filter(|node| live(node)).count() < wanted
            {
                return Some("unassigned");
            }
            inactive |= copies.moving.is_some()
                || copies
                    .replicas
                    .iter()
                    .any(|node| !copies.in_sync.contains(node));
        }
    }
    inactive.then_some("inactive")
}

/// Milliseconds since the Unix epoch as OpenSearch writes `unassigned_info.at`.
fn time(ms: u64) -> String {
    edgewit_core::date_render::render(
        "strict_date_optional_time",
        i64::try_from(ms).unwrap_or(i64::MAX),
    )
}

/// A duration as OpenSearch's `TimeValue` prints it: in the largest unit, with up to one decimal.
fn duration(ms: u64) -> String {
    let units = [
        (86_400_000, "d"),
        (3_600_000, "h"),
        (60_000, "m"),
        (1000, "s"),
    ];
    for (size, unit) in units {
        if ms >= size {
            let tenths = ms * 10 / size;
            return if tenths.is_multiple_of(10) {
                format!("{}{unit}", tenths / 10)
            } else {
                format!("{}.{}{unit}", tenths / 10, tenths % 10)
            };
        }
    }
    format!("{ms}ms")
}

#[cfg(test)]
mod tests;
