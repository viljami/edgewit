//! What a request for the cluster's health waits for, all of it at once.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-health/#query-parameters>

use std::cmp::Ordering;

use edgewit_core::error::IndexError;

use super::{Health, Status};
use crate::{active_shards::copies, error::OpenSearchError, params};

/// How urgent the changes are that `wait_for_events` waits for.
const PRIORITIES: [&str; 6] = ["IMMEDIATE", "URGENT", "HIGH", "NORMAL", "LOW", "LANGUID"];

/// Each way to write a comparison with the number of nodes, and the orders that meet it. The first that fits is meant.
const COMPARISONS: [(&str, &str, &[Ordering]); 9] = [
    (">=", "", &[Ordering::Greater, Ordering::Equal]),
    ("ge(", ")", &[Ordering::Greater, Ordering::Equal]),
    ("<=", "", &[Ordering::Less, Ordering::Equal]),
    ("le(", ")", &[Ordering::Less, Ordering::Equal]),
    (">", "", &[Ordering::Greater]),
    ("gt(", ")", &[Ordering::Greater]),
    ("<", "", &[Ordering::Less]),
    ("lt(", ")", &[Ordering::Less]),
    ("", "", &[Ordering::Equal]),
];

/// The conditions of a request.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Waits {
    status: Option<Status>,
    /// The number of nodes, and how the cluster's may compare to it.
    nodes: Option<(i32, &'static [Ordering])>,
    active: Option<Active>,
    settled: bool,
    started: bool,
}

/// The copies that must be active.
#[derive(Debug, PartialEq, Eq)]
enum Active {
    All,
    AtLeast(u64),
}

impl Waits {
    /// The conditions that `query` names.
    ///
    /// # Errors
    ///
    /// A 400 for a value that is none.
    pub(super) fn parse(query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        let status = params::last(query, "wait_for_status").map(status);
        let settled = params::boolean(query, "wait_for_no_relocating_shards")?;
        let started = params::boolean(query, "wait_for_no_initializing_shards")?;
        let active = params::last(query, "wait_for_active_shards").map(copies);
        if let Some(priority) = params::last(query, "wait_for_events") {
            let priority = priority.to_uppercase();
            if !PRIORITIES.contains(&priority.as_str()) {
                return Err(no_constant("common.Priority", &priority));
            }
        }
        let nodes = params::last(query, "wait_for_nodes").filter(|nodes| !nodes.is_empty());
        Ok(Self {
            status: status.transpose()?,
            nodes: nodes.map(compared).transpose()?,
            active: match active.transpose()? {
                None | Some(Some(0)) => None,
                Some(None) => Some(Active::All),
                Some(Some(count)) => Some(Active::AtLeast(count)),
            },
            settled: settled.unwrap_or(false),
            started: started.unwrap_or(false),
        })
    }

    /// Whether `health` meets every condition.
    pub(super) fn met(&self, health: &Health) -> bool {
        self.status.is_none_or(|status| health.status >= status)
            && self.nodes.is_none_or(|(count, orders)| {
                let nodes = i32::try_from(health.nodes).unwrap_or(i32::MAX);
                orders.contains(&nodes.cmp(&count))
            })
            && match self.active {
                None => true,
                Some(Active::All) => health.unassigned == 0 && health.initializing == 0,
                Some(Active::AtLeast(count)) => health.active >= count,
            }
            && (!self.settled || health.relocating == 0)
            && (!self.started || health.initializing == 0)
    }
}

fn status(name: &str) -> Result<Status, OpenSearchError> {
    Status::parse(name)
        .ok_or_else(|| no_constant("cluster.health.ClusterHealthStatus", &name.to_uppercase()))
}

/// OpenSearch's report of Java's failed lookup of `name` in `list`.
fn no_constant(list: &str, name: &str) -> OpenSearchError {
    OpenSearchError::illegal_argument(format!("No enum constant org.opensearch.{list}.{name}"))
}

/// The number of nodes in `text`, such as `3`, `>=3` or `ge(3)`, and how the cluster's may compare to it.
fn compared(text: &str) -> Result<(i32, &'static [Ordering]), OpenSearchError> {
    let (count, orders) = COMPARISONS
        .iter()
        .find_map(|(before, after, orders)| {
            let count = text.strip_prefix(before)?;
            Some((count.strip_suffix(after).unwrap_or(count), *orders))
        })
        .unwrap_or((text, &[Ordering::Equal]));
    let count = count
        .parse()
        .map_err(|_| IndexError::number_format(count))?;
    Ok((count, orders))
}

#[cfg(test)]
mod tests;
