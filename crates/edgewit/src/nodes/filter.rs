//! Which nodes the `{node_id}` of a path means, as OpenSearch's `DiscoveryNodes.resolveNodes` reads it.
//! <https://docs.opensearch.org/3.10/api-reference/nodes-apis/index/#node-filters>

use std::collections::BTreeMap;

use edgewit_cluster::Member;
use edgewit_core::catalog::glob_matches;

use crate::{cat::cluster::host_of, node::Node};

/// What a filter can ask of a node.
#[derive(Debug, Clone, Copy)]
struct Candidate<'a> {
    id: &'a str,
    name: &'a str,
    ip: &'a str,
    roles: &'a [String],
    attributes: &'a BTreeMap<String, String>,
    is_manager: bool,
    is_local: bool,
}

/// Whether a comma list of node ids, names, patterns, roles and attributes selects this node, the only one there is.
pub(crate) fn selects(node: &Node, list: &str) -> bool {
    let candidate = Candidate {
        id: &node.id,
        name: &node.name,
        ip: &node.publish_address().ip().to_string(),
        roles: &node.sorted_roles(),
        attributes: &node.attributes,
        is_manager: true,
        is_local: true,
    };
    candidate.is_in(list)
}

/// As [`selects`] for `member` of a cluster: `_local` is the node `local`, `_cluster_manager` the elected manager.
pub(crate) fn selects_member(member: &Member, is_manager: bool, local: &str, list: &str) -> bool {
    let candidate = Candidate {
        id: &member.id,
        name: &member.name,
        ip: &host_of(&member.http),
        roles: &member.roles,
        attributes: &member.attributes,
        is_manager,
        is_local: member.id == local,
    };
    candidate.is_in(list)
}

impl Candidate<'_> {
    /// Each part of `list` can add the node; a role with `false` takes it away again.
    fn is_in(&self, list: &str) -> bool {
        list.split(',')
            .fold(false, |selected, part| self.after(part, selected))
    }

    fn after(&self, part: &str, selected: bool) -> bool {
        match part {
            "_all" => return true,
            "_local" => return selected || self.is_local,
            "_cluster_manager" | "_master" => return selected || self.is_manager,
            _ => {}
        }
        let names = [self.id, self.name, self.ip];
        let selected = selected || names.iter().any(|name| glob_matches(part, name));
        let Some((name, value)) = part.split_once(':') else {
            return selected;
        };
        match self.has_role(name) {
            Some(true) if value == "false" => false,
            Some(has) => selected || (has && ["true", ""].contains(&value)),
            None => selected || self.has_attribute(name, value),
        }
    }

    /// `None` when `name` is no role that a filter can name.
    fn has_role(&self, name: &str) -> Option<bool> {
        let has = |name: &str| self.roles.iter().any(|role| role == name);
        let is_manager = has("cluster_manager") || has("master");
        match name {
            "data" | "ingest" => Some(has(name)),
            "cluster_manager" | "master" => Some(is_manager),
            "coordinating_only" => Some(!is_manager && !has("data") && !has("ingest")),
            _ => None,
        }
    }

    fn has_attribute(&self, name: &str, value: &str) -> bool {
        let mut attributes = self.attributes.iter();
        attributes.any(|(has, of)| glob_matches(name, has) && glob_matches(value, of))
    }
}

#[cfg(test)]
mod tests;
