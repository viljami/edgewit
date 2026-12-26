//! The processors that route documents and searches by what they say (ADR 0297), and `split_to_fields`, as OpenSearch 3.10.1
//! runs them.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/hierarchical-routing/>

use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Edgewit's own tests hold its processors against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/ingest/routing/routings.json");

fn cases(name: &str) -> Vec<Value> {
    let mut list: Value = serde_json::from_str(LIST).unwrap();
    let Value::Array(cases) = list[name].take() else {
        panic!("no {name}")
    };
    cases
}

/// What the list has of an `error`.
fn told(error: &Value) -> Value {
    let kept = [
        "type",
        "reason",
        "processor_type",
        "property_name",
        "processor_tag",
    ];
    let kept = kept.into_iter().filter_map(|name| {
        let value = error.get(name)?;
        Some((name.to_owned(), value.clone()))
    });
    Value::Object(kept.collect())
}

/// Refuses `others`, the cases with another answer than the list's.
fn none(others: &[String]) {
    assert!(others.is_empty(), "{}", others.join("\n"));
}

#[tokio::test]
async fn documents_are_changed_as_listed() {
    let mut others = Vec::new();
    for case in cases("ingest") {
        let body = json!({"pipeline": {"processors": [case["processor"]]}, "docs": [case["doc"]]});
        let path = "/_ingest/pipeline/_simulate";
        let (status, answer) = call("POST", path, Some(&body.to_string())).await;
        let result = &answer["docs"][0];
        let found = if let Some(error) = answer.get("error") {
            json!({"status": status.as_u16(), "error": told(error)})
        } else if let Some(error) = result.get("error") {
            json!({"error": told(error)})
        } else {
            let doc = &result["doc"];
            json!({"routing": doc["_routing"], "source": doc["_source"]})
        };
        if found != case["answer"] {
            others.push(format!("{case}\n  {found}"));
        }
    }
    none(&others);
}

/// A `global` aggregation counts every document of the shards that a search reaches, whatever it looks for.
#[tokio::test]
async fn searches_reach_the_shards_listed() {
    let name = unique_name("routed");
    let keyword = json!({"type": "keyword"});
    let body = json!({
        "settings": {"number_of_shards": 7, "number_of_replicas": 0},
        "mappings": {"properties": {
            "p": keyword, "t": keyword, "d": {"type": "date"}, "x": {"type": "text"},
            "n": {"type": "nested", "properties": {"p": keyword}},
        }},
    });
    put_index(&name, Some(&body)).await;
    let line = |id| format!("{{\"index\":{{\"_id\":\"{id}\"}}}}\n{{}}\n");
    let lines: String = (0..60).map(line).collect();
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    let mut others = Vec::new();
    for case in cases("searches") {
        let ids = json!({"terms": {"field": "_id", "size": 100, "order": {"_key": "asc"}}});
        let mut body = json!({
            "size": 0, "search_pipeline": {"request_processors": case["processors"]},
            "aggs": {"all": {"global": {}, "aggs": {"ids": ids}}},
        });
        if !case["query"].is_null() {
            body["query"] = case["query"].clone();
        }
        let routing = case["routing"].as_str();
        let routing = routing.map(|routing| format!("?routing={routing}"));
        let path = format!("/{name}/_search{}", routing.unwrap_or_default());
        let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
        let found = if let Some(error) = answer.get("error") {
            json!({"status": status.as_u16(), "error": told(error)})
        } else {
            let buckets = answer["aggregations"]["all"]["ids"]["buckets"].as_array();
            let ids = buckets
                .unwrap()
                .iter()
                .map(|id| id["key"].as_str().unwrap());
            let ids: Vec<&str> = ids.collect();
            json!({"shards": answer["_shards"]["total"], "ids": ids.join(" ")})
        };
        if found != case["answer"] {
            others.push(format!("{case}\n  {found}"));
        }
    }
    delete_index_quietly(&name).await;
    none(&others);
}

/// A document and the search that looks for it meet on one shard: through the default pipelines of an index, in a `_msearch`
/// and in a scroll.
#[tokio::test]
async fn a_routed_search_finds_what_was_routed() {
    let name = unique_name("routed-both");
    let options = json!({"path_field": "path", "anchor_depth": 1});
    let ingest = json!({"processors": [{"hierarchical_routing": options}]});
    let search = json!({"request_processors": [{"hierarchical_routing_search": options}]});
    let stored = [
        (format!("/_ingest/pipeline/{name}"), ingest),
        (format!("/_search/pipeline/{name}"), search),
    ];
    for (path, body) in &stored {
        ok("PUT", path, Some(&body.to_string())).await;
    }
    let settings = json!({
        "index.number_of_shards": 5, "index.number_of_replicas": 0,
        "index.default_pipeline": name, "index.search.default_pipeline": name,
    });
    let mappings = json!({"properties": {"path": {"type": "keyword"}}});
    let body = json!({"settings": settings, "mappings": mappings});
    put_index(&name, Some(&body)).await;
    let paths = ["a/x", "a/y", "b/x", "c/x", "d/x"];
    let line = |path| format!("{{\"index\":{{}}}}\n{}\n", json!({"path": path}));
    let lines: String = paths.map(line).concat();
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    let query = json!({"query": {"prefix": {"path": "a/"}}});
    let one = ok(
        "POST",
        &format!("/{name}/_search"),
        Some(&query.to_string()),
    )
    .await;
    let scroll = format!("/{name}/_search?scroll=1m");
    let scrolled = ok("POST", &scroll, Some(&query.to_string())).await;
    let pairs = format!("{{\"index\":\"{name}\"}}\n{query}\n");
    let several = ok("POST", "/_msearch", Some(&pairs)).await;
    for answer in [&one, &scrolled, &several["responses"][0]] {
        assert_eq!(answer["_shards"]["total"], 1, "{answer}");
        assert_eq!(answer["hits"]["total"]["value"], 2, "{answer}");
    }
    let id = json!({"scroll_id": scrolled["_scroll_id"]});
    ok("DELETE", "/_search/scroll", Some(&id.to_string())).await;
    delete_index_quietly(&name).await;
    for (path, _) in &stored {
        ok("DELETE", path, None).await;
    }
}
