//! The documents in a sample, for the `top_hits` inside it. A shard knows them only while it has the search at hand, so the
//! aggregation engine lists them beside what else is in the bucket: as a `terms` on `_index` with one on `_id` inside,
//! which nodes send each other as any other.

use std::sync::LazyLock;

use serde_json::{Value, json};

use crate::{aggs::request::Agg, json_tree};

/// What the list is called in the bucket, until [`take`] takes it out.
const NAME: &str = "_picked";
/// What the documents of an index are called in it.
const IDS: &str = "ids";

/// The aggregation that lists the documents of a bucket.
///
/// # Panics
///
/// Never: it is a request that every version reads.
pub(super) fn agg() -> Agg {
    static LIST: LazyLock<Option<Agg>> = LazyLock::new(|| {
        let all = |field: &str| json!({"field": field, "size": i32::MAX});
        let ids = json!({IDS: {"terms": all("_id")}});
        let list = json!({"aggs": {NAME: {"terms": all("_index"), "aggs": ids}}});
        let node = json_tree::parse(&list.to_string()).ok()?;
        super::super::parse(node.fields()?.first()?).ok()?.pop()
    });
    LIST.clone().expect("a request that can be read")
}

/// Takes the list out of `bucket`: the query for the documents in it, as query DSL.
pub fn take(bucket: &mut Value) -> Option<Value> {
    let list = bucket.as_object_mut()?.remove(NAME)?;
    let of_index = |index: &Value| {
        let ids = index[IDS]["buckets"].as_array().into_iter().flatten();
        let ids: Vec<&Value> = ids.map(|id| &id["key"]).collect();
        json!({"bool": {"filter": [
            {"term": {"_index": index["key"]}},
            {"ids": {"values": ids}},
        ]}})
    };
    let indices = list["buckets"].as_array()?;
    if indices.is_empty() {
        return Some(json!({"match_none": {}}));
    }
    let picked: Vec<Value> = indices.iter().map(of_index).collect();
    Some(json!({"bool": {"should": picked}}))
}

#[cfg(test)]
mod tests;
