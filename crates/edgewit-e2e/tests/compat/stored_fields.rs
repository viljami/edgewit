//! `stored_fields`: the values of fields whose mapping has `store: true`, as OpenSearch 3.10.1 shows them (ADR 0367).
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/retrieve-specific-fields/>

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    index::{delete_index_quietly, unique_name},
    mapped_source::answers,
};

/// Asks `requests` of an index with these `mappings` and `documents`.
async fn asked(
    mappings: Value,
    documents: &[Value],
    requests: Vec<(&str, &str, Value)>,
) -> Vec<Value> {
    let id = unique_name("stored-fields");
    let settings = json!({"number_of_shards": 1, "number_of_replicas": 0, "index.knn": true});
    let line = |(at, document): (usize, &Value)| {
        format!("{{\"index\":{{\"_id\":\"{at}\",\"routing\":\"r\"}}}}\n{document}\n")
    };
    let lines: Vec<String> = documents.iter().enumerate().map(line).collect();
    let made = [
        (
            "PUT",
            "/ID",
            json!({"settings": settings, "mappings": mappings}),
        ),
        ("POST", "/ID/_bulk?refresh=true", lines.concat().into()),
    ];
    let done = answers(&id, &made).await;
    assert_eq!(done[1]["answer"]["errors"], false, "{done:?}");
    let found = answers(&id, &requests).await;
    delete_index_quietly(&id).await;
    found
}

/// A field of each type under a name of its own, with the values it has in one document after the other.
fn types() -> Vec<(String, Value, Vec<Value>)> {
    serde_json::from_str(include_str!("stored_field_types.json")).unwrap()
}

/// Every type that takes `store`, and what it keeps of its values.
#[tokio::test]
async fn the_values_of_each_type() {
    let mut properties = Map::new();
    let mut documents = vec![json!({}); 6];
    for (name, mut field, values) in types() {
        field["store"] = true.into();
        for (document, value) in documents.iter_mut().zip(values) {
            document[&name] = value;
        }
        properties.insert(name, field);
    }
    let paths: Vec<String> = (0..documents.len())
        .map(|id| format!("/ID/_search?q=_id:{id}"))
        .collect();
    let all = json!({"stored_fields": "*"});
    let requests = paths
        .iter()
        .map(|path| ("POST", path.as_str(), all.clone()));
    let mappings = json!({ "properties": properties });
    assert_json_snapshot!(asked(mappings, &documents, requests.collect()).await);
}

fn search(body: Value) -> (&'static str, &'static str, Value) {
    ("POST", "/ID/_search", body)
}

/// Which fields a name asks for: patterns and aliases in a search, and nothing but its own name where a document is
/// read by its id.
#[tokio::test]
async fn names_and_patterns() {
    let kept = json!({"type": "keyword", "store": true});
    let mappings = json!({"properties": {
        "v": {"type": "text", "fields": {"raw": kept}},
        "a": {"type": "alias", "path": "v.raw"},
        "o": {"properties": {"k": kept, "n": {"type": "long", "store": true}}},
        "all": kept,
        "from": {"type": "keyword", "copy_to": "all"},
        "z": {"type": "keyword"},
    }});
    let documents = [
        json!({"v": ["x y", "z"], "o": [{"k": "1", "n": 2}, {"k": "0"}], "from": ["d", "c"], "z": "q"}),
    ];
    let names = [
        json!("*"),
        json!(["v.raw", "a", "z", "nope"]),
        json!("v"),
        json!(["v.*", "*raw"]),
        json!("o.*"),
        json!("all"),
        json!(["*", "_source"]),
        json!([]),
        json!("a,all"),
        json!([1]),
        json!("o"),
        json!(["_none_", "all"]),
        json!([null]),
        json!({"a": 1}),
        json!(true),
    ];
    let mut requests: Vec<_> = names
        .into_iter()
        .map(|names| search(json!({"stored_fields": names})))
        .collect();
    for path in [
        "/ID/_search?stored_fields=v.raw,o.k",
        "/ID/_doc/0?routing=r&stored_fields=v.raw,o.k,z",
        "/ID/_doc/0?routing=r&stored_fields=*,a",
        "/ID/_doc/0?routing=r&stored_fields=o",
        "/ID/_doc/0?routing=r&stored_fields=all&_source=z",
        "/ID/_doc/0?routing=r&stored_fields=",
        "/ID/_doc/0?routing=r&stored_fields=&_source=z",
        "/ID/_doc/0?routing=r&_source=false",
        "/ID/_mget?stored_fields=all",
    ] {
        let body = if path.contains("_mget") {
            json!({"docs": [{"_id": "0", "routing": "r"}, {"_id": "0", "routing": "r", "stored_fields": ["o.k", "_source"]}, {"_id": "0", "routing": "r", "stored_fields": "o"}, {"_id": "0", "routing": "r", "stored_fields": []}, {"_id": "0", "routing": "r", "_source": false}]})
        } else {
            Value::Null
        };
        requests.push(("GET", path, body));
    }
    assert_json_snapshot!(asked(mappings, &documents, requests).await);
}

/// What else a search shows beside them.
#[tokio::test]
async fn beside_the_rest_of_a_hit() {
    let kept = json!({"type": "keyword", "store": true});
    let mappings = json!({"_source": {"excludes": ["k"]}, "properties": {
        "k": kept, "n": {"type": "long"},
        "o": {"type": "nested", "properties": {"k": kept}},
        "r": {"type": "nested", "include_in_root": true, "properties": {"k": kept}},
    }});
    let documents = [
        json!({"k": ["b", "a", "b"], "n": 1, "o": [{"k": "1"}, {"k": "2"}], "r": [{"k": "4"}, {"k": "3"}]}),
    ];
    let nested = |inner: Value| json!({"nested": {"path": "o", "query": {"match_all": {}}, "inner_hits": inner}});
    let requests = vec![
        search(json!({"stored_fields": "*"})),
        search(json!({"stored_fields": "k", "docvalue_fields": ["k"]})),
        search(json!({"stored_fields": "k", "docvalue_fields": ["k"], "fields": ["k", "n"]})),
        search(json!({"stored_fields": "k", "_source": true, "version": true})),
        search(json!({"stored_fields": ["_source", "k"], "_source": false})),
        search(json!({"stored_fields": "_none_", "docvalue_fields": ["k"]})),
        search(json!({"stored_fields": "_none_", "_source": true})),
        search(json!({"stored_fields": "_none_", "fields": ["k"]})),
        search(json!({"stored_fields": "_none_", "_source": false})),
        search(
            json!({"stored_fields": "k", "query": nested(json!({"stored_fields": ["o.k", "k"]}))}),
        ),
        search(
            json!({"_source": false, "query": nested(json!({"stored_fields": "*", "_source": true}))}),
        ),
        search(json!({"_source": false, "query": nested(json!({"stored_fields": "_none_"}))})),
        search(json!({"_source": false, "query": nested(json!({"stored_fields": "o"}))})),
        search(json!({"stored_fields": "_none_", "query": nested(json!({"_source": false}))})),
        search(json!({"size": 0, "aggs": {"h": {"top_hits": {"stored_fields": ["k"]}}}})),
        search(
            json!({"_source": false, "query": {"match_all": {}}, "collapse": {"field": "n", "inner_hits": {"name": "i", "stored_fields": ["k"]}}}),
        ),
    ];
    assert_json_snapshot!(asked(mappings, &documents, requests).await);
}

/// `_explain` shows the document only when it is asked to.
#[tokio::test]
async fn an_explained_document() {
    let mappings =
        json!({"properties": {"k": {"type": "keyword", "store": true}, "o": {"properties": {}}}});
    let documents = [json!({"k": "b", "n": 1})];
    let ask = json!({"query": {"term": {"k": "b"}}});
    let shown = [
        "",
        "&_source=true",
        "&_source=n",
        "&_source=",
        "&_source=false",
        "&_source_includes=n",
        "&_source_excludes=n",
        "&stored_fields=k",
        "&stored_fields=",
        "&stored_fields=*",
        "&stored_fields=_none_",
        "&stored_fields=_source",
        "&stored_fields=k&_source=n",
        "&stored_fields=k&_source=false",
        "&stored_fields=o",
    ];
    let paths: Vec<String> = shown
        .iter()
        .map(|shown| format!("/ID/_explain/0?routing=r{shown}"))
        .collect();
    let mut requests: Vec<_> = paths
        .iter()
        .map(|path| ("GET", path.as_str(), ask.clone()))
        .collect();
    let other = json!({"query": {"term": {"k": "c"}}});
    requests.push(("GET", "/ID/_explain/0?routing=r&_source=n", other));
    requests.push(("GET", "/ID/_explain/nope?_source=n", ask));
    let mut found = asked(mappings, &documents, requests).await;
    for answer in &mut found {
        if let Some(answer) = answer["answer"].as_object_mut() {
            answer.remove("explanation");
        }
    }
    assert_json_snapshot!(found);
}
