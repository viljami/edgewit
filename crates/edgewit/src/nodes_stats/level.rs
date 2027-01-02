//! `level` of `_nodes/stats`: the statistics of the node's indices, of each index, or of each shard.

use edgewit_core::{
    catalog::with_hidden,
    engine::Engine,
    error::IndexError,
    index_stats::{self, Asked},
};
use serde_json::{Map, Value, json};

use crate::{node::Node, params};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Level {
    Node,
    Indices,
    Shards,
}

impl Level {
    /// The one that `query` names.
    ///
    /// # Errors
    ///
    /// A 400 for any other word, where OpenSearch answers with a 200 in which every node failed.
    pub(super) fn of(query: &[(String, String)]) -> Result<Self, IndexError> {
        match params::last(query, "level") {
            None | Some("node") => Ok(Self::Node),
            Some("indices") => Ok(Self::Indices),
            Some("shards") => Ok(Self::Shards),
            Some(other) => Err(IndexError::illegal_argument(format!(
                "level parameter must be one of [indices] or [node] or [shards] but was [{other}]"
            ))),
        }
    }

    /// Adds the statistics of each index or shard to `totals`, those of `node`.
    pub(super) fn show(
        self,
        totals: &mut Value,
        engine: &Engine,
        node: &Node,
        (metrics, groups): (&[&str], &str),
    ) -> Result<(), IndexError> {
        if self == Self::Node {
            return Ok(());
        }
        let asked = Asked {
            metrics,
            groups,
            shards_of: (self == Self::Shards).then_some(node.id.as_str()),
            ..Asked::default()
        };
        let mut stats = index_stats::stats(engine, &with_hidden("_all"), &asked)?;
        let Some(indices) = stats["indices"].as_object_mut() else {
            return Ok(());
        };
        let each = indices.iter_mut().map(|(name, index)| {
            let shown = match self {
                Self::Shards => shards(index["shards"].take()),
                Self::Node | Self::Indices => index["total"].take(),
            };
            (name.clone(), shown)
        });
        let each: Map<String, Value> = each.collect();
        let name = if self == Self::Shards {
            "shards"
        } else {
            "indices"
        };
        totals[name] = Value::Object(each);
        Ok(())
    }
}

/// `shards`, an object of copies by number, as `_nodes/stats` lists them: one object for each.
fn shards(shards: Value) -> Value {
    let Value::Object(shards) = shards else {
        return json!([]);
    };
    let each = shards.into_iter().map(|(number, mut copies)| {
        let copy = copies[0].take();
        json!({ number: copy })
    });
    each.collect()
}
