//! The names OpenSearch keeps for its metadata fields, such as `_id`: neither a document nor a mapping may give them, at its
//! root (ADR 0162).
//! <https://docs.opensearch.org/3.10/mappings/metadata-fields/index/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{call::call, index::unique_name, transcript::Transcript};

const NAMES: [&str; 10] = [
    "_data_stream_timestamp",
    "_field_names",
    "_id",
    "_ignored",
    "_index",
    "_nested_path",
    "_routing",
    "_seq_no",
    "_source",
    "_version",
];

/// The error of a request that is refused with a 400, and that of its root cause.
async fn refused(path: &str, body: &Value) -> [String; 2] {
    let (status, answer) = call("PUT", path, Some(&body.to_string())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let error = &answer["error"];
    [error, &error["root_cause"][0]].map(|error| {
        format!(
            "{}: {}",
            error["type"].as_str().unwrap(),
            error["reason"].as_str().unwrap()
        )
    })
}

/// Whatever `dynamic` says.
#[rstest]
#[tokio::test]
async fn a_document_may_not_give_them(#[values("true", "false", "strict")] dynamic: &str) {
    let index = unique_name("metadata-documents");
    let body = json!({"mappings": {"dynamic": dynamic}});
    call("PUT", &format!("/{index}"), Some(&body.to_string())).await;

    for name in NAMES {
        let errors = refused(&format!("/{index}/_doc/1"), &json!({name: "x"})).await;

        assert_eq!(
            errors,
            [
                format!(
                    "mapper_parsing_exception: failed to parse field [{name}] of type [{name}] in document with id '1'. Preview of field's value: 'x'"
                ),
                format!(
                    "mapper_parsing_exception: Field [{name}] is a metadata field and cannot be added inside a document. Use the index API request parameters."
                ),
            ]
        );
    }
    call("DELETE", &format!("/{index}"), None).await;
}

#[rstest]
#[case::field("keyword", "defined more than once")]
#[case::object("object", "defined both as an object and a field")]
#[case::nested("nested", "defined both as an object and a field")]
#[tokio::test]
async fn a_mapping_may_not_name_them(#[case] kind: &str, #[case] why: &str) {
    for name in NAMES {
        let body = json!({"mappings": {"properties": {name: {"type": kind}}}});

        let [error, _] = refused(&format!("/{}", unique_name("metadata-mapping")), &body).await;

        assert_eq!(
            error,
            format!(
                "mapper_parsing_exception: Failed to parse mapping [_doc]: Field [{name}] is {why}"
            )
        );
    }
}

/// Every form of a value, and the names where they are free.
#[tokio::test]
async fn values_and_places() {
    let mut t = Transcript::create("metadata-values", &json!({})).await;
    for document in [
        json!({"_id": null}),
        json!({"_id": []}),
        json!({"_id": [[], ["x", 1]]}),
        json!({"_id": {"a": 1}}),
        json!({"_id.a": 1}),
        json!({"o": {"_id": 1, "_source": "x"}, "o._index": true}),
        json!({"_type": 1, "_score": 2, "_size": 3}),
    ] {
        t.send(
            "PUT",
            "/{index}/_doc/1?filter_path=error,status,result",
            Some(&document.to_string()),
        )
        .await;
    }
    for properties in [
        json!({"_id": {"type": "keyword"}}),
        json!({"o": {"properties": {"_version": {"type": "long"}}}}),
        json!({"_type": {"type": "long"}}),
    ] {
        let body = json!({"properties": properties}).to_string();
        t.send("PUT", "/{index}/_mapping", Some(&body)).await;
    }
    t.send("GET", "/{index}/_mapping", None).await;
    assert_json_snapshot!(t.finish().await);
}
