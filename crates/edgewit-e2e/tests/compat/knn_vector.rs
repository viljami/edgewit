//! The `knn_vector` field type: its parameters, the documents it takes, and how it is shown.
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/knn-vector/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, get_index, put_index, unique_name},
    transcript::Transcript,
};

/// The status and the root cause of an error.
fn why(answer: &Value) -> String {
    let error = &answer["error"]["root_cause"][0];
    format!(
        "{} {}: {}",
        answer["status"],
        error["type"].as_str().unwrap_or_default(),
        error["reason"].as_str().unwrap_or_default()
    )
}

/// What becomes of a field of 8 dimensions with each of `params`, in an index with `settings`.
async fn mapped(settings: &Value, params: Vec<Value>) -> Vec<String> {
    let mut lines = Vec::new();
    for params in params {
        let mut field = json!({"type": "knn_vector", "dimension": 8});
        for (name, value) in params.as_object().unwrap() {
            field[name] = value.clone();
        }
        let name = unique_name("knn-field");
        let body = json!({"settings": settings, "mappings": {"properties": {"v": field}}});
        let response = put_index(&name, Some(&body)).await;
        let shown = if response.status().is_success() {
            get_index(&name).await["mappings"]["properties"]["v"].to_string()
        } else {
            why(&response.json().await.unwrap())
        };
        delete_index_quietly(&name).await;
        lines.push(format!("{params} => {shown}"));
    }
    lines
}

#[tokio::test]
async fn parameters_are_checked_and_shown() {
    let params = vec![
        json!({}),
        json!({"dimension": "4"}),
        json!({"dimension": 4.7}),
        json!({"dimension": 0}),
        json!({"dimension": null}),
        json!({"dimension": 16001}),
        json!({"data_type": "FLOAT"}),
        json!({"data_type": "half_float"}),
        json!({"data_type": "byte", "mode": "on_disk"}),
        json!({"data_type": "byte", "compression_level": "4x"}),
        json!({"data_type": "binary"}),
        json!({"data_type": "binary", "dimension": 12}),
        json!({"data_type": "binary", "space_type": "l2"}),
        json!({"data_type": "int"}),
        json!({"space_type": "L2"}),
        json!({"space_type": "l1"}),
        json!({"space_type": "x"}),
        json!({"mode": "in_memory", "compression_level": "1x"}),
        json!({"mode": "on_disk"}),
        json!({"mode": "x"}),
        json!({"compression_level": "3x"}),
        json!({"compression_level": "32x"}),
        json!({"engine": "faiss", "compression_level": "4x"}),
        json!({"engine": "x"}),
        json!({"doc_values": true, "store": true}),
        json!({"ignore_above": 3}),
        json!({"doc_values": null}),
        json!({"store": null}),
        json!({"index": null}),
        json!({"meta": {"unit": "words"}, "copy_to": "w"}),
        json!({"fields": {"raw": {"type": "knn_vector", "dimension": 8}}}),
        json!({"coerce": true}),
        json!({"null_value": [1]}),
        json!({"method": {"name": "hnsw"}}),
        json!({"method": {"name": "hnsw", "engine": "lucene", "space_type": "innerproduct", "parameters": {"m": 8}}}),
        json!({"method": {"name": "hnsw", "parameters": {"x": 1}}}),
        json!({"method": {"name": "hnsw", "parameters": {"m": "x"}}}),
        json!({"method": {"name": "hnsw", "parameters": {"m": 0}}}),
        json!({"method": {"name": "hnsw", "engine": "x"}}),
        json!({"method": {"name": "hnsw", "engine": "nmslib"}}),
        json!({"method": {"name": "hnsw", "x": 1}}),
        json!({"method": {"name": "ivf"}}),
        json!({"method": {"name": "flat"}}),
        json!({"method": {"name": "x"}}),
        json!({"method": {}}),
        json!({"method": "x"}),
        json!({"method": {"name": "hnsw", "space_type": "l2"}, "space_type": "innerproduct"}),
    ];
    assert_json_snapshot!(mapped(&json!({"index.knn": true}), params).await);
}

#[tokio::test]
async fn without_index_knn_a_field_is_for_scripts() {
    let params = vec![
        json!({}),
        json!({"space_type": "l1"}),
        json!({"dimension": 17000}),
        json!({"method": {"name": "hnsw"}}),
        json!({"mode": "on_disk"}),
    ];
    assert_json_snapshot!(mapped(&json!({}), params).await);
}

/// The fields `f` (float), `h` (half), `b` (byte), `i` (bits), `c` (compared by direction) and `o.v` in objects.
async fn index() -> Transcript {
    let field = |params: Value| {
        let mut field = json!({"type": "knn_vector", "dimension": 2});
        for (name, value) in params.as_object().unwrap() {
            field[name] = value.clone();
        }
        field
    };
    let body = json!({
        "settings": {"index.knn": true, "number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "f": field(json!({})),
            "h": field(json!({"data_type": "half_float"})),
            "b": field(json!({"data_type": "byte"})),
            "i": field(json!({"data_type": "binary", "dimension": 8})),
            "c": field(json!({"space_type": "cosinesimil"})),
            "o": {"properties": {"v": field(json!({}))}},
        }},
    });
    Transcript::create("knn-docs", &body).await
}

#[tokio::test]
async fn documents_are_taken_or_refused() {
    let mut t = index().await;
    let mut lines = Vec::new();
    for doc in [
        json!({"f": [1, "2.5"]}),
        json!({"f": "AACAPwAAgD8="}),
        json!({"f": null}),
        json!({"f": [1]}),
        json!({"f": 5}),
        json!({"f": []}),
        json!({"f": [1, "x"]}),
        json!({"f": [1e39, 1]}),
        json!({"f": ["NaN", 1]}),
        json!({"f": "AQ=="}),
        json!({"h": [65504, 1e-9]}),
        json!({"h": [70000, 1]}),
        json!({"b": [-128, 127]}),
        json!({"b": [1, 2.5]}),
        json!({"b": [1, 200]}),
        json!({"i": [7]}),
        json!({"i": [1, 2]}),
        json!({"c": [0, 1]}),
        json!({"c": [0, 0]}),
        json!({"c": [1e-30, 0]}),
        json!({"o": [{"v": [1, 2]}, {"v": null}]}),
        json!({"o": [{"v": [1, 2]}, {"v": [1, 2]}]}),
    ] {
        let body = doc.to_string();
        let answer = t.send("PUT", "/{index}/_doc/1", Some(&body)).await;
        let shown = match answer["result"].as_str() {
            Some(result) => result.to_owned(),
            None => why(&answer),
        };
        lines.push(format!("{doc} => {shown}"));
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}

#[tokio::test]
async fn vectors_are_shown_and_a_field_does_not_change() {
    let mut t = index().await;
    let doc = json!({"f": [1.5, 2.5], "h": [1, 2], "b": [1, -1], "i": [7]}).to_string();
    t.setup("PUT", "/{index}/_doc/1?refresh=true", &doc).await;
    let shown = r#"{"_source":false,"fields":["f","b"],"docvalue_fields":["f","h"]}"#;
    let answer = t.send("POST", "/{index}/_search", Some(shown)).await;
    let mut lines = vec![answer["hits"]["hits"][0]["fields"].to_string()];
    let caps = t.send("GET", "/{index}/_field_caps?fields=f", None).await;
    lines.push(caps["fields"]["f"].to_string());
    for params in [
        json!({"dimension": 3}),
        json!({"dimension": 2, "data_type": "byte"}),
        json!({"dimension": 2, "space_type": "l2"}),
        json!({"dimension": 2, "method": {"name": "hnsw"}}),
        json!({"dimension": 2, "mode": "on_disk"}),
        json!({"dimension": 2}),
    ] {
        let mut field = params.clone();
        field["type"] = json!("knn_vector");
        let body = json!({"properties": {"f": field}}).to_string();
        let answer = t.send("PUT", "/{index}/_mapping", Some(&body)).await;
        let shown = if answer["acknowledged"] == true {
            "acknowledged".to_owned()
        } else {
            why(&answer)
        };
        lines.push(format!("{params} => {shown}"));
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}

#[tokio::test]
async fn settings_are_shown_and_some_change() {
    let body = json!({"settings": {
        "index.knn": true, "index.knn.algo_param.ef_search": 50, "index.knn.advanced.approximate_threshold": 5,
        "index.knn.derived_source.enabled": true,
    }});
    let mut t = Transcript::create("knn-settings", &body).await;
    let mut lines = Vec::new();
    for body in [
        json!({"index.knn.algo_param.ef_search": 100}),
        json!({"index.knn.algo_param.ef_search": 1}),
        json!({"index.knn.advanced.approximate_threshold": -1}),
        json!({"index.knn.advanced.approximate_threshold": -2}),
        json!({"index.knn.disk.vector.shard_level_rescoring_disabled": "x"}),
    ] {
        let answer = t
            .send("PUT", "/{index}/_settings", Some(&body.to_string()))
            .await;
        let shown = if answer["acknowledged"] == true {
            "acknowledged".to_owned()
        } else {
            why(&answer)
        };
        lines.push(format!("{body} => {shown}"));
    }
    let shown = t.send("GET", "/{index}/_settings", None).await;
    let shown = shown["{index}"]["settings"]["index"].as_object().unwrap();
    for (name, value) in shown.iter().filter(|(name, _)| name.starts_with("knn")) {
        lines.push(format!("{name}: {value}"));
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}

#[tokio::test]
async fn a_vector_is_copied_and_found_by_whether_it_is_there() {
    let field = json!({"type": "knn_vector", "dimension": 2});
    let mut copied = field.clone();
    copied["copy_to"] = json!("w");
    let body = json!({
        "settings": {"index.knn": true, "number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"v": copied, "w": field, "k": {"type": "keyword"}}},
    });
    let mut t = Transcript::create("knn-copies", &body).await;
    t.setup("PUT", "/{index}/_doc/1", r#"{"v": [1, 2]}"#).await;
    t.setup("PUT", "/{index}/_doc/2?refresh=true", r#"{"k": "a"}"#)
        .await;
    let mut lines = Vec::new();
    for query in [
        json!({"knn": {"w": {"vector": [1, 1], "k": 2}}}),
        json!({"exists": {"field": "w"}}),
        json!({"exists": {"field": "v*"}}),
        json!({"query_string": {"query": "w:*"}}),
    ] {
        let body = json!({"query": query, "_source": false}).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        let hits = answer["hits"]["hits"].as_array().unwrap();
        let found: Vec<String> = hits
            .iter()
            .map(|hit| format!("{} {}", hit["_id"], hit["_score"]))
            .collect();
        lines.push(format!("{query} => {found:?}"));
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}
