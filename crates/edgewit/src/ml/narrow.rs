//! Searches of clients in indices that belong to the node: with security on, they show no more than the documents that the
//! client may see.

use edgewit_core::error::IndexError;
use serde_json::{Value, json};

use crate::{error::OpenSearchError, internal, node::Node};

/// The parts of a search that show no more than the documents which its query finds. With security on there are no others:
/// a `global` aggregation, for one, would count the documents of other users.
const PRIVATE: [&str; 14] = [
    "query",
    "from",
    "size",
    "sort",
    "search_after",
    "track_total_hits",
    "_source",
    "fields",
    "docvalue_fields",
    "stored_fields",
    "highlight",
    "min_score",
    "version",
    "seq_no_primary_term",
];

/// Makes the search `body` find only what `narrow` finds too. `what` names what is searched.
pub(super) fn to(
    node: &Node,
    what: &str,
    mut body: Value,
    narrow: impl IntoIterator<Item = Value>,
) -> Result<Value, OpenSearchError> {
    check(node, what, &body)?;
    let query = body["query"].take();
    let query = Some(query).filter(|query| !query.is_null());
    let query = query.unwrap_or_else(|| json!({"match_all": {}}));
    let filters: Vec<_> = narrow.into_iter().collect();
    body["query"] = json!({"bool": {"must": [query], "filter": filters}});
    body["version"] = true.into();
    body["seq_no_primary_term"] = true.into();
    Ok(body)
}

/// Refuses the search `body` if it would show more than what it finds.
fn check(node: &Node, what: &str, body: &Value) -> Result<(), OpenSearchError> {
    let parts = body.as_object();
    let parts = parts.ok_or_else(|| IndexError::parse("a search must be an object"))?;
    let private = |name: &String| PRIVATE.contains(&name.as_str());
    if node.forwarder.secured
        && let Some(other) = parts.keys().find(|name| !private(name))
    {
        return Err(OpenSearchError::security(format!(
            "a search in {what} cannot have [{other}] while security is on"
        )));
    }
    internal::check_reach(node, body)
}
