//! What a document must be to be indexed: a JSON object whose fields the mapping allows, with values of the mapped
//! types. Strict mappings refuse unmapped fields, `dynamic: false` keeps them in `_source` only.
//! <https://docs.opensearch.org/3.10/field-types/>

use edgewit_e2e::{base_url, client};
use insta::assert_json_snapshot;
use reqwest::{StatusCode, header::CONTENT_TYPE};
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    documents::strict_index,
    index::{delete_index_quietly, put_index, unique_name},
    transcript::Transcript,
};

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

/// The texts of a parser about the inside of a document differ; its kinds do not.
#[rstest]
#[case::no_object(
    "[1]",
    "not_x_content_exception",
    "Compressor detection can only be called on some xcontent bytes or compressed xcontent bytes"
)]
#[case::two(
    r#"{"a":1}{"b":2}"#,
    "illegal_argument_exception",
    "Malformed content, found extra data after parsing: START_OBJECT"
)]
#[case::a_number_after(
    r#"{"a":1} 5"#,
    "illegal_argument_exception",
    "Malformed content, found extra data after parsing: VALUE_NUMBER"
)]
#[case::cut(r#"{"a":"#, "unexpected_end_of_input_exception", "")]
#[case::cut_in_a_list(r#"{"a":[1,2"#, "unexpected_end_of_input_exception", "")]
#[case::one_comma_more(r#"{"a":1,}"#, "json_parse_exception", "")]
#[case::no_quotes("{a:1}", "json_parse_exception", "")]
#[case::a_bare_word(r#"{"a":tru}"#, "json_parse_exception", "")]
#[tokio::test]
async fn the_cause_says_why_a_document_is_not_read(
    #[case] document: &str,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let name = unique_name("docs-cause");
    put_index(&name, None).await;
    let (status, alone) = call("PUT", &format!("/{name}/_doc/1"), Some(document)).await;
    let bulk = format!("{{\"index\":{{}}}}\n{document}\n");
    let bulk = ok("POST", &format!("/{name}/_bulk"), Some(&bulk)).await;
    delete_index_quietly(&name).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{alone}");
    for error in [&alone["error"], &bulk["items"][0]["index"]["error"]] {
        assert_eq!(error["reason"], "failed to parse", "{error}");
        let cause = &error["caused_by"];
        assert_eq!(cause["type"], kind, "{error}");
        assert!(
            cause["reason"].as_str().unwrap().starts_with(reason),
            "{error}"
        );
    }
}

#[tokio::test]
async fn a_source_that_is_not_valid_utf8_is_refused() {
    // A raw 0xFF byte in a string value is not valid UTF-8. OpenSearch's JSON parser refuses the
    // document with a mapper_parsing_exception ("failed to parse"); Edgewit must do the same rather
    // than silently replacing the byte. The caused_by differs per parser, so only the root cause is
    // pinned (the compat harness drops caused_by for the same reason).
    let name = unique_name("docs-utf8");
    put_index(&name, None).await;
    let response = client()
        .post(format!("{}/{name}/_doc/1", base_url()))
        .header(CONTENT_TYPE, "application/json")
        .body(b"{\"msg\":\"ab\xffcd\"}".to_vec())
        .send()
        .await
        .unwrap();
    let status = response.status();
    let error: Value = response.json().await.unwrap();
    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    let root = &error["error"]["root_cause"][0];
    assert_eq!(root["type"], "mapper_parsing_exception", "{error}");
    assert_eq!(root["reason"], "failed to parse", "{error}");
}
