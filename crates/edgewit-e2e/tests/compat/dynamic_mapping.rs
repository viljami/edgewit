//! `dynamic: true`, as OpenSearch 3.10.1 answers it: new fields get the default dynamic types and are searchable
//! right away. Field types are compared one by one: Edgewit's `keyword` subfield has no `ignore_above`.
//! <https://docs.opensearch.org/3.10/field-types/#dynamic-mapping>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// A fresh index with `dynamic: true` and only `title` mapped.
async fn dynamic_index(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"dynamic": true, "properties": {"title": {"type": "keyword"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    name
}

fn count(answer: &Value) -> &Value {
    &answer["hits"]["total"]["value"]
}

#[tokio::test]
async fn new_fields_are_mapped_and_searchable() {
    let index = dynamic_index("dynamic").await;
    let first = r#"{"title":"a","city":"New York","visits":3,"ratio":0.5,"vip":true,"seen":"2026-12-17","owner":{"id":7}}"#;
    let (status, answer) = call("PUT", &format!("/{index}/_doc/1?refresh=true"), Some(first)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let bulk = r#"{"index":{"_id":"2"}}
{"title":"b","city":"Helsinki","visits":10,"tags":["x","y"]}
{"update":{"_id":"1"}}
{"doc":{"note":"updated"}}
"#;
    let (status, answer) = call("POST", &format!("/{index}/_bulk?refresh=true"), Some(bulk)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["errors"], false, "{answer}");

    let mapping = ok("GET", &format!("/{index}/_mapping"), None).await;
    let city = ok(
        "POST",
        &format!("/{index}/_search"),
        Some(r#"{"query":{"match":{"city":"york"}}}"#),
    )
    .await;
    let exact = ok(
        "POST",
        &format!("/{index}/_search"),
        Some(r#"{"query":{"term":{"city.keyword":"Helsinki"}}}"#),
    )
    .await;
    let range = ok(
        "POST",
        &format!("/{index}/_search"),
        Some(r#"{"query":{"range":{"visits":{"gte":5}}}}"#),
    )
    .await;
    let date = ok(
        "POST",
        &format!("/{index}/_search"),
        Some(r#"{"query":{"range":{"seen":{"gte":"2026-12-01"}}}}"#),
    )
    .await;
    let note = ok(
        "POST",
        &format!("/{index}/_search"),
        Some(r#"{"query":{"match":{"note":"updated"}}}"#),
    )
    .await;

    delete_index_quietly(&index).await;
    let properties = &mapping[&index]["mappings"]["properties"];
    assert_eq!(mapping[&index]["mappings"]["dynamic"], "true", "{mapping}");
    for (field, kind) in [
        ("title", "keyword"),
        ("city", "text"),
        ("visits", "long"),
        ("ratio", "float"),
        ("vip", "boolean"),
        ("seen", "date"),
        ("tags", "text"),
        ("note", "text"),
    ] {
        assert_eq!(properties[field]["type"], kind, "{field}: {mapping}");
    }
    assert_eq!(
        properties["city"]["fields"]["keyword"]["type"], "keyword",
        "{mapping}"
    );
    assert_eq!(
        properties["owner"]["properties"]["id"]["type"], "long",
        "{mapping}"
    );
    assert_eq!(count(&city), 1, "{city}");
    assert_eq!(count(&exact), 1, "{exact}");
    assert_eq!(count(&range), 1, "{range}");
    assert_eq!(count(&date), 1, "{date}");
    assert_eq!(count(&note), 1, "{note}");
}

#[tokio::test]
async fn a_value_of_another_type_is_refused_once_mapped() {
    let index = dynamic_index("dynamic-conflict").await;
    let (status, answer) = call("PUT", &format!("/{index}/_doc/1"), Some(r#"{"visits":3}"#)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    let (status, answer) = call(
        "PUT",
        &format!("/{index}/_doc/2"),
        Some(r#"{"visits":"many"}"#),
    )
    .await;

    delete_index_quietly(&index).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        answer["error"]["type"], "mapper_parsing_exception",
        "{answer}"
    );
}
