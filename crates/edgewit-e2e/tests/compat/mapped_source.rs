//! `_source` in mappings, as OpenSearch 3.10.1 has it (ADR 0365): what of a document requests see, and that searches find
//! it by the rest all the same. <https://docs.opensearch.org/3.10/field-types/metadata-fields/source/>

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, unique_name},
};

/// What an answer says besides what differs between two runs.
const PASSING: [&str; 9] = [
    "took",
    "timed_out",
    "_shards",
    "index_uuid",
    "node",
    "batches",
    "throttled_millis",
    "failed_shards",
    "terminated_early",
];

fn lasting(value: Value) -> Value {
    match value {
        Value::Object(fields) => {
            let kept = fields.into_iter();
            let kept = kept.filter(|(name, _)| !PASSING.contains(&name.as_str()));
            kept.map(|(name, value)| (name, lasting(value)))
                .collect::<Map<_, _>>()
                .into()
        }
        Value::Array(items) => items.into_iter().map(lasting).collect(),
        other => other,
    }
}

/// Asks each of `requests`, with `ID` for the name `id`, and gives the answers in order with their status.
pub async fn answers(id: &str, requests: &[(&str, &str, Value)]) -> Vec<Value> {
    let mut answers = Vec::new();
    for (method, path, body) in requests {
        let body = match body {
            Value::Null => None,
            Value::String(lines) => Some(lines.replace("ID", id)),
            body => Some(body.to_string().replace("ID", id)),
        };
        let (status, answer) = call(method, &path.replace("ID", id), body.as_deref()).await;
        let answer = lasting(answer).to_string().replace(id, "ID");
        let answer: Value = serde_json::from_str(&answer).unwrap();
        answers.push(json!({
            "request": format!("{method} {path}"), "status": status.as_u16(), "answer": answer,
        }));
    }
    answers
}

fn properties() -> Value {
    json!({
        "k": {"type": "keyword"},
        "n": {"type": "integer"},
        "t": {"type": "text"},
        "st": {"type": "text", "store": true},
        "g": {"type": "geo_shape"},
        "v": {"type": "nested", "properties": {"a": {"type": "keyword"}, "b": {"type": "keyword"}}},
    })
}

/// An index of two documents whose mapping has this `_source`.
async fn create(source: &Value) -> String {
    let id = unique_name("mapped-source");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"_source": source, "properties": properties()},
    });
    let whole = json!({
        "k": "x", "n": 1, "t": "quick brown fox", "st": "stored text",
        "g": {"type": "point", "coordinates": [1, 2]},
        "v": [{"a": "1", "b": "2"}, {"a": "3", "b": "4"}],
    });
    let requests = [
        ("PUT", "/ID", body),
        ("PUT", "/ID/_doc/1", whole),
        (
            "PUT",
            "/ID/_doc/2?refresh=true",
            json!({"n": 2, "k": "y", "t": "quick fox"}),
        ),
    ];
    for answer in answers(&id, &requests).await {
        assert!(answer["status"].as_u64() < Some(300), "{answer}");
    }
    id
}

#[rstest]
#[case::left_out("left_out", json!({"excludes": ["t", "k", "g", "v.b", "st"]}))]
#[case::chosen("chosen", json!({"includes": ["n", "v"], "excludes": ["v.b"]}))]
#[case::off("off", json!({"enabled": false}))]
#[tokio::test]
async fn requests_see_what_the_mapping_shows(#[case] name: &str, #[case] source: Value) {
    let id = create(&source).await;
    let one = json!({"term": {"_id": "1"}});
    let nested = json!({"path": "v", "query": {"term": {"v.b": "4"}}});
    let with = |inner: Value| {
        let mut nested = nested.clone();
        nested["inner_hits"] = inner;
        json!({"nested": nested})
    };
    let fetched = answers(
        &id,
        &[
            ("GET", "/ID/_mapping/field/_source", json!(null)),
            ("GET", "/ID/_doc/1", json!(null)),
            ("GET", "/ID/_doc/1?_source_includes=n,k", json!(null)),
            ("GET", "/ID/_source/1", json!(null)),
            ("HEAD", "/ID/_source/1", json!(null)),
            ("HEAD", "/ID/_doc/1", json!(null)),
            ("GET", "/ID/_mget", json!({"ids": ["1", "3"]})),
            ("GET", "/ID/_termvectors/1?fields=t,st&field_statistics=false", json!(null)),
            // Found by what is left out.
            ("POST", "/ID/_search", json!({"query": {"term": {"k": "x"}}})),
            ("POST", "/ID/_search", json!({"query": one, "_source": ["k", "n"]})),
            ("POST", "/ID/_search", json!({"query": one, "_source": false, "fields": ["k", "n"]})),
            ("POST", "/ID/_search", json!({"query": one, "_source": false, "docvalue_fields": ["k", "n"]})),
            ("POST", "/ID/_search", json!({
                "query": {"multi_match": {"query": "stored quick", "fields": ["st", "t"]}},
                "sort": ["n"], "_source": false, "highlight": {"fields": {"st": {}, "t": {}}},
            })),
            ("POST", "/ID/_search", json!({"query": with(json!({})), "_source": false})),
            ("POST", "/ID/_search", json!({"query": with(json!({"docvalue_fields": ["v.b"]})), "_source": false})),
            ("POST", "/ID/_search", json!({
                "query": {"terms": {"n": {"index": "ID", "id": "1", "path": "n"}}}, "_source": false,
            })),
            ("POST", "/ID/_search", json!({
                "query": {"terms": {"k": {"index": "ID", "id": "1", "path": "k"}}}, "_source": false,
            })),
            ("POST", "/ID/_search", json!({
                "query": {"geo_shape": {"g": {"indexed_shape": {"index": "ID", "id": "1", "path": "g"}}}},
                "_source": false,
            })),
        ],
    )
    .await;
    delete_index_quietly(&id).await;
    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("reads", fetched);
    });
}

#[rstest]
#[case::left_out("left_out", json!({"excludes": ["t", "k", "g", "v.b", "st"]}))]
#[case::off("off", json!({"enabled": false}))]
#[tokio::test]
async fn updates_and_copies_start_from_what_requests_see(
    #[case] name: &str,
    #[case] source: Value,
) {
    let id = create(&source).await;
    let updates = "{\"update\":{\"_index\":\"ID\",\"_id\":\"1\"}}\n{\"doc\":{\"n\":6}}\n\
                   {\"update\":{\"_index\":\"ID\",\"_id\":\"4\"}}\n{\"doc\":{\"n\":4,\"k\":\"z\"},\"doc_as_upsert\":true}\n";
    let done = answers(
        &id,
        &[
            // A copy of the index itself keeps what its documents were indexed with.
            ("PUT", "/ID/_settings", json!({"index.blocks.write": true})),
            (
                "PUT",
                "/ID/_clone/ID-clone",
                json!({"settings": {"index.blocks.write": null, "index.number_of_replicas": 0}}),
            ),
            (
                "GET",
                "/_cluster/health/ID-clone?wait_for_status=green&timeout=30s&filter_path=status",
                json!(null),
            ),
            (
                "POST",
                "/ID-clone/_search",
                json!({"query": {"term": {"k": "x"}}}),
            ),
            ("PUT", "/ID/_settings", json!({"index.blocks.write": null})),
            (
                "POST",
                "/_reindex?refresh=true",
                json!({"source": {"index": "ID"}, "dest": {"index": "ID-copy"}}),
            ),
            ("GET", "/ID-cop*/_count?q=n:1", json!(null)),
            // An update writes the document without what it does not see.
            (
                "POST",
                "/ID/_update/1?refresh=true",
                json!({"doc": {"n": 5}, "_source": true}),
            ),
            (
                "POST",
                "/ID/_search",
                json!({"query": {"term": {"k": "x"}}}),
            ),
            (
                "POST",
                "/ID/_update/3",
                json!({"doc": {"n": 3, "k": "w"}, "doc_as_upsert": true, "_source": true}),
            ),
            ("GET", "/ID/_doc/3", json!(null)),
            ("POST", "/_bulk?refresh=true", json!(updates)),
            (
                "POST",
                "/ID/_update_by_query?refresh=true",
                json!({"query": {"term": {"_id": "2"}}}),
            ),
            (
                "POST",
                "/ID/_search",
                json!({"query": {"term": {"k": "y"}}}),
            ),
            (
                "POST",
                "/ID/_delete_by_query?refresh=true",
                json!({"query": {"term": {"_id": "2"}}}),
            ),
        ],
    )
    .await;
    delete_index_quietly(&id).await;
    delete_index_quietly(&format!("{id}-clone")).await;
    delete_index_quietly(&format!("{id}-copy")).await;
    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("writes", done);
    });
}

#[tokio::test]
async fn a_mapping_takes_these_values() {
    let id = unique_name("mapped-source");
    let mut taken = Vec::new();
    for source in [
        json!({}),
        json!(null),
        json!(true),
        json!(["a"]),
        json!({"enabled": "false"}),
        json!({"enabled": "x"}),
        json!({"enabled": null}),
        json!({"excludes": null}),
        json!({"excludes": []}),
        json!({"excludes": [1, "b"]}),
        json!({"includes": ["a"], "excludes": ["a.b"], "enabled": true}),
        json!({"enabled": false, "excludes": ["a"]}),
        json!({"compress": true}),
    ] {
        let body = json!({"mappings": {"_source": source}});
        let requests = [("PUT", "/ID", body), ("GET", "/ID/_mapping", json!(null))];
        let shown = answers(&id, &requests).await;
        taken.push(json!({"_source": source, "answers": shown}));
        delete_index_quietly(&id).await;
    }
    assert_json_snapshot!("values_of_a_mapping", taken);
}

#[tokio::test]
async fn an_index_keeps_the_one_it_has() {
    let id = unique_name("mapped-source");
    let put = |source: Value| ("PUT", "/ID/_mapping", json!({"_source": source}));
    let changes = answers(
        &id,
        &[
            ("PUT", "/ID", json!({})),
            put(json!({"excludes": ["a", "b.*"]})),
            put(json!({"excludes": ["a", "b.*"]})),
            put(json!({"enabled": true})),
            put(json!({"enabled": false, "includes": ["c"]})),
            (
                "PUT",
                "/ID/_mapping",
                json!({"properties": {"a": {"type": "keyword"}}}),
            ),
            ("GET", "/ID/_mapping", json!(null)),
        ],
    )
    .await;
    delete_index_quietly(&id).await;
    assert_json_snapshot!("changes_of_a_mapping", changes);
}

#[tokio::test]
async fn the_last_layer_of_a_template_gives_it() {
    let id = unique_name("mapped-source");
    let layer = |source: Value| json!({"template": {"mappings": {"_source": source}}});
    let mut template = layer(json!({"includes": ["b"]}));
    template["index_patterns"] = json!(["ID-*"]);
    template["composed_of"] = json!(["ID"]);
    template["priority"] = json!(700);
    let own = json!({"mappings": {"_source": {"excludes": ["c"]}}});
    let made = answers(
        &id,
        &[
            (
                "PUT",
                "/_component_template/ID",
                layer(json!({"excludes": ["a"]})),
            ),
            ("PUT", "/_index_template/ID", template),
            ("PUT", "/ID-1", json!({})),
            ("PUT", "/ID-2", own),
            ("GET", "/ID-1/_mapping", json!(null)),
            ("GET", "/ID-2/_mapping", json!(null)),
            ("DELETE", "/ID-1", json!(null)),
            ("DELETE", "/ID-2", json!(null)),
            ("DELETE", "/_index_template/ID", json!(null)),
            ("DELETE", "/_component_template/ID", json!(null)),
        ],
    )
    .await;
    assert_json_snapshot!("layers_of_a_template", made);
}

/// An `_source` pattern takes an object out of a list when nothing of it is left, in a mapping and in a search.
#[rstest]
#[case(&["l.x"])]
#[case(&["*.x"])]
#[case(&["l*q"])]
#[case(&["k*"])]
#[case(&["o.p.y.x"])]
#[case(&["o.p.y", "l.w"])]
#[tokio::test]
async fn lists_lose_the_objects_that_are_left_empty(#[case] excludes: &[&str]) {
    let id = unique_name("mapped-source");
    let document = json!({
        "l": [{"x": 1}, {"x": 2, "w": 1}, {}],
        "m": [{"x": 1}],
        "o": {"p": [{"x": 1}, {"y": {"x": 1}}]},
    });
    let mapping = json!({"mappings": {"_source": {"excludes": excludes}}});
    let shown = answers(
        &id,
        &[
            ("PUT", "/ID", mapping),
            ("PUT", "/ID-all/_doc/1?refresh=true", document.clone()),
            ("PUT", "/ID/_doc/1", document),
            ("GET", "/ID/_doc/1", json!(null)),
            (
                "POST",
                "/ID-all/_search",
                json!({"_source": {"excludes": excludes}}),
            ),
        ],
    )
    .await;
    delete_index_quietly(&id).await;
    delete_index_quietly(&format!("{id}-all")).await;
    let (got, found) = (&shown[3]["answer"], &shown[4]["answer"]["hits"]["hits"][0]);
    assert_eq!(got["_source"], found["_source"]);
    let name = excludes.join("_").replace(['.', '*'], "-");
    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("objects_in_lists", got["_source"]);
    });
}
