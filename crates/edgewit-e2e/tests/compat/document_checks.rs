//! What a document must be to be indexed: a JSON object whose fields the mapping allows, with values of the mapped
//! types. Strict mappings refuse unmapped fields, `dynamic: false` keeps them in `_source` only.
//! <https://docs.opensearch.org/3.10/field-types/>

use insta::assert_json_snapshot;
use serde_json::json;

use crate::{documents::strict_index, transcript::Transcript};

#[tokio::test]
async fn strict_mapping_refuses_unmapped_fields() {
    let mut t = Transcript::create("docs-strict", &strict_index()).await;
    t.send("PUT", "/{index}/_doc/1", Some(r#"{"title":"a","extra":1}"#))
        .await;
    t.send(
        "PUT",
        "/{index}/_doc/1",
        Some(r#"{"meta":{"a":"x","c":1}}"#),
    )
    .await;
    t.send("PUT", "/{index}/_doc/1", Some(r#"{"meta":"flat"}"#))
        .await;
    t.send("PUT", "/{index}/_doc/1", Some(r#"{"title":{"x":1}}"#))
        .await;
    t.send("GET", "/{index}/_doc/1", None).await;
    t.send(
        "PUT",
        "/{index}/_doc/1",
        Some(r#"{"meta.a":"dotted","title":null}"#),
    )
    .await;
    t.send("GET", "/{index}/_doc/1", None).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn dynamic_false_keeps_unmapped_fields_in_source() {
    let body = json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {"dynamic": false, "properties": {"title": {"type": "keyword"}}}
    });
    let mut t = Transcript::create("docs-dynamic-false", &body).await;
    t.send(
        "PUT",
        "/{index}/_doc/1",
        Some(r#"{"title":"a","extra":{"x":[1,2]},"z":true}"#),
    )
    .await;
    t.send("GET", "/{index}/_doc/1", None).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn values_must_fit_their_field_types() {
    let body = json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {"dynamic": "strict", "properties": {
            "k": {"type": "keyword"},
            "l": {"type": "long"},
            "i": {"type": "integer"},
            "s": {"type": "short"},
            "b": {"type": "byte"},
            "d": {"type": "double"},
            "f": {"type": "float"},
            "flag": {"type": "boolean"},
            "ts": {"type": "date"},
            "epoch": {"type": "date", "format": "epoch_millis"}
        }}
    });
    let mut t = Transcript::create("docs-values", &body).await;
    for doc in [
        r#"{"k":5,"l":"7","i":1.9,"s":-3,"b":127,"d":"1.5","f":2,"flag":"true","ts":"2024-01-02","epoch":1700000000000}"#,
        r#"{"k":true,"l":[1,2],"flag":false,"ts":"2024-01-02T03:04:05.678Z","epoch":"1700000000000"}"#,
        r#"{"k":["a","b"],"l":null,"ts":1700000000000}"#,
        r#"{"l":"abc"}"#,
        r#"{"l":true}"#,
        r#"{"l":9223372036854775808}"#,
        r#"{"i":2147483648}"#,
        r#"{"s":40000}"#,
        r#"{"b":300}"#,
        r#"{"d":"x"}"#,
        r#"{"flag":"yes"}"#,
        r#"{"flag":1}"#,
        r#"{"ts":"not-a-date"}"#,
        r#"{"epoch":"2024-01-02"}"#,
        r#"{"k":{"x":1}}"#,
        r#"{"l":[1,"x"]}"#,
    ] {
        t.send("PUT", "/{index}/_doc/1", Some(doc)).await;
    }
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn a_document_must_be_a_json_object() {
    let mut t = Transcript::create("docs-body", &strict_index()).await;
    for body in [
        "not json",
        "[1]",
        "",
        "null",
        "1",
        r#"{"title":"a"} trailing"#,
    ] {
        t.send("PUT", "/{index}/_doc/1", Some(body)).await;
    }
    t.send("PUT", "/{index}/_doc/1", None).await;
    t.send("POST", "/{index}/_doc", Some("[1]")).await;
    assert_json_snapshot!(t.finish().await);
}
