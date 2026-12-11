//! `POST /{index}/_update/{id}`: partial updates with `doc`, `upsert`, `doc_as_upsert` and `detect_noop`.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-document/>

use insta::assert_json_snapshot;

use crate::{documents::strict_index, transcript::Transcript};

#[tokio::test]
async fn update_merges_doc_into_source() {
    let mut t = Transcript::create("docs-update", &strict_index()).await;
    t.send(
        "POST",
        "/{index}/_update/1",
        Some(r#"{"doc":{"title":"a"}}"#),
    )
    .await;
    t.send(
        "PUT",
        "/{index}/_doc/1",
        Some(r#"{"title":"a","meta":{"a":"x","b":1}}"#),
    )
    .await;
    t.send(
        "POST",
        "/{index}/_update/1",
        Some(r#"{"doc":{"meta":{"b":2}}}"#),
    )
    .await;
    t.send("GET", "/{index}/_doc/1", None).await;
    t.send(
        "POST",
        "/{index}/_update/1",
        Some(r#"{"doc":{"meta":{"b":2}}}"#),
    )
    .await;
    t.send(
        "POST",
        "/{index}/_update/1",
        Some(r#"{"doc":{"meta":{"b":2}},"detect_noop":false}"#),
    )
    .await;
    t.send(
        "POST",
        "/{index}/_update/1",
        Some(r#"{"doc":{"title":null,"n":5}}"#),
    )
    .await;
    t.send("GET", "/{index}/_doc/1", None).await;
    t.send(
        "POST",
        "/{index}/_update/1",
        Some(r#"{"doc":{"meta":null}}"#),
    )
    .await;
    t.send("GET", "/{index}/_doc/1", None).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn update_can_insert_a_missing_document() {
    let mut t = Transcript::create("docs-upsert", &strict_index()).await;
    let upsert = r#"{"doc":{"title":"d"},"upsert":{"title":"u","n":1}}"#;
    t.send("POST", "/{index}/_update/2", Some(upsert)).await;
    t.send("GET", "/{index}/_doc/2", None).await;
    t.send("POST", "/{index}/_update/2", Some(upsert)).await;
    t.send("GET", "/{index}/_doc/2", None).await;
    let doc_as_upsert = r#"{"doc":{"title":"d"},"doc_as_upsert":true}"#;
    t.send("POST", "/{index}/_update/3", Some(doc_as_upsert))
        .await;
    t.send("POST", "/{index}/_update/3", Some(doc_as_upsert))
        .await;
    t.send("GET", "/{index}/_doc/3", None).await;
    t.send(
        "POST",
        "/{index}/_update/4",
        Some(r#"{"upsert":{"title":"u"}}"#),
    )
    .await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn update_refuses_bad_requests() {
    let mut t = Transcript::create("docs-update-errors", &strict_index()).await;
    t.send("PUT", "/{index}/_doc/1", Some(r#"{"title":"a"}"#))
        .await;
    for body in [
        r#"{"doc":{"extra":1}}"#,
        r#"{"doc":{"n":"abc"}}"#,
        r"{}",
        r#"{"doc":{"title":"x"},"unknown":1}"#,
        r#"{"doc":1}"#,
        r#"{"doc":{"title":"x"},"detect_noop":"maybe"}"#,
        r#"{"upsert":{"extra":1},"doc":{"title":"x"}}"#,
        "not json",
    ] {
        t.send("POST", "/{index}/_update/1", Some(body)).await;
    }
    t.send(
        "POST",
        "/{index}/_update/9",
        Some(r#"{"doc":{"title":"x"},"upsert":{"extra":1}}"#),
    )
    .await;
    t.send("GET", "/{index}/_doc/1", None).await;
    assert_json_snapshot!(t.finish().await);
}
