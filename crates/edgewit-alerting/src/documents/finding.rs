//! A finding: that a document matched queries of a monitor, whether a trigger fired or not.

use serde_json::{Value, json};

/// The start of the names of the indices with the findings of each month.
pub const HISTORY: &str = ".opensearch-alerting-finding-history-";

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub id: String,
    /// The fields as OpenSearch shows and keeps them.
    pub body: Value,
}

/// The settings and mappings of the indices that findings are kept in.
#[must_use]
pub fn index() -> Value {
    let words =
        json!({"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}});
    let keyword = json!({"type": "keyword"});
    json!({
        "settings": {"index": {"hidden": true, "number_of_shards": 1, "auto_expand_replicas": "0-1"}},
        "mappings": {"dynamic": false, "properties": {
            "id": keyword,
            "related_doc_ids": keyword,
            "correlated_doc_ids": keyword,
            "monitor_id": keyword,
            "monitor_name": words,
            "index": keyword,
            "queries": {"properties": {
                "id": keyword,
                "name": keyword,
                "query": {"type": "text"},
                "tags": keyword,
                "fields": keyword,
            }},
            "timestamp": {"type": "date"},
            "execution_id": keyword,
        }},
    })
}
