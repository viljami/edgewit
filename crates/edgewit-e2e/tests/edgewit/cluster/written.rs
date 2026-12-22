//! The indexes the writers write to, and what every copy of them holds.

use std::collections::{BTreeMap, BTreeSet};

use reqwest::Method;
use serde_json::{Value, json};

use super::{
    load::{Documents, Record},
    nodes::{Api, NAMES},
};

/// One index replicates documents, one segments, and one has no replicas and no refresh, so what a killed node holds
/// of it is only in that node's write-ahead log.
pub const WRITTEN: [&str; 3] = ["orders", "events", "journal"];

pub fn mappings() -> Value {
    json!({"properties": {"team": {"type": "keyword"}, "n": {"type": "long"}}})
}

/// Creates `indices`, some of [`WRITTEN`].
pub async fn create(api: &Api, indices: &[&str]) {
    for index in indices {
        let settings = match *index {
            "orders" => json!({"number_of_shards": 3, "number_of_replicas": 1}),
            "events" => {
                json!({"number_of_shards": 1, "number_of_replicas": 2, "replication": {"type": "SEGMENT"}})
            }
            _ => json!({"number_of_shards": 3, "number_of_replicas": 0, "refresh_interval": "-1"}),
        };
        let body = json!({"mappings": mappings(), "settings": settings});
        api.ok(0, Method::PUT, &format!("/{index}"), Some(&body))
            .await;
    }
}

/// Every copy of every index written to holds exactly what the writers were told, read through every node.
pub async fn check(api: &Api, record: &Record) {
    let record = record.lock().unwrap().clone();
    for at in 0..NAMES.len() {
        every_copy_is_in_sync(api, at).await;
    }
    api.ok(0, Method::POST, "/_refresh", None).await;
    for (index, told) in &record {
        let copies: &[&str] = if index == "journal" {
            &["_primary"]
        } else {
            &["_primary", "_replica"]
        };
        for (at, name) in NAMES.iter().enumerate() {
            for copy in copies {
                let held = documents(api, at, index, copy).await;
                let what = format!("the {copy} copies of {index}, through {name}");
                assert_same(&held, told, &what);
            }
        }
    }
}

/// Waits until node `at` knows a copy of every shard on every node that should hold one. A cluster that was green while
/// it was written to may have taken a replica out of sync since, such as after a pause of a busy machine.
async fn every_copy_is_in_sync(api: &Api, at: usize) {
    let path =
        "/_cluster/health?wait_for_status=green&wait_for_no_relocating_shards=true&timeout=60s";
    let health = api.ok(at, Method::GET, path, None).await;
    assert_eq!(health["timed_out"], false, "{health}");
}

/// Fails naming the documents that `held` and `told` do not agree on, not all of both.
pub fn assert_same(held: &Documents, told: &Documents, what: &str) {
    let ids: BTreeSet<&String> = held.keys().chain(told.keys()).collect();
    let wrong: Vec<String> = ids
        .into_iter()
        .filter(|id| held.get(*id) != told.get(*id))
        .map(|id| {
            let shown = |documents: &Documents| {
                documents
                    .get(id)
                    .map_or_else(|| "nothing".to_owned(), Value::to_string)
            };
            format!("{id}: holds {}, acknowledged {}", shown(held), shown(told))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{what}: {} documents differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Every document `copy` (`_primary` or `_replica`) of `index` holds, read through node `at` with a scroll.
pub async fn documents(api: &Api, at: usize, index: &str, copy: &str) -> Documents {
    let mut found = BTreeMap::new();
    let path = format!("/{index}/_search?scroll=1m&size=40&preference={copy}");
    let mut page = api.ok(at, Method::POST, &path, Some(&json!({}))).await;
    loop {
        assert_eq!(page["_shards"]["failed"], 0, "{index} {copy}: {page}");
        let hits = page["hits"]["hits"].as_array().expect("hits");
        if hits.is_empty() {
            break;
        }
        for hit in hits {
            let id = hit["_id"].as_str().expect("_id").to_owned();
            let before = found.insert(id, hit["_source"].clone());
            assert!(before.is_none(), "{index} {copy}: {hit} came twice");
        }
        let next = json!({"scroll": "1m", "scroll_id": page["_scroll_id"]});
        page = api
            .ok(at, Method::POST, "/_search/scroll", Some(&next))
            .await;
    }
    let done = json!({"scroll_id": page["_scroll_id"]});
    api.ok(at, Method::DELETE, "/_search/scroll", Some(&done))
        .await;
    found
}
