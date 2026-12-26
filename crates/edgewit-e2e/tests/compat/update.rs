//! `POST /{index}/_update/{id}`: partial updates with `doc`, `upsert`, `doc_as_upsert` and `detect_noop`.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-document/>

use insta::assert_json_snapshot;

use crate::{
    call::{ok, refused},
    documents::strict_index,
    index::{delete_index_quietly, unique_name},
    transcript::Transcript,
};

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

/// `scripted_upsert` tells how a script runs, so it changes nothing beside a `doc`.
#[tokio::test]
async fn the_flags_and_the_shape_of_an_update_are_read() {
    let name = unique_name("update-shape");
    let lines = "{\"index\":{\"_id\":\"1\"}}\n{\"n\":1}\n";
    ok("POST", &format!("/{name}/_bulk"), Some(lines)).await;
    let path = format!("/{name}/_update/1");
    let answer = ok(
        "POST",
        &path,
        Some(r#"{"doc":{"n":2},"scripted_upsert":true}"#),
    )
    .await;
    assert_eq!(answer["result"], "updated");
    for (body, reason) in [
        (
            "[]",
            "[1:1] [UpdateRequest] Expected START_OBJECT but was: START_ARRAY",
        ),
        (
            "1",
            "[1:1] [UpdateRequest] Expected START_OBJECT but was: VALUE_NUMBER",
        ),
        (
            r#"{"doc":{"n":2},"scripted_upsert":"yes"}"#,
            "[1:34] [UpdateRequest] failed to parse field [scripted_upsert]",
        ),
        (
            r#"{"doc":{"n":2},"detect_noop":"yes"}"#,
            "[1:30] [UpdateRequest] failed to parse field [detect_noop]",
        ),
    ] {
        assert_eq!(
            refused("POST", &path, Some(body)).await,
            (
                400,
                "x_content_parse_exception".to_owned(),
                reason.to_owned()
            ),
            "{body}"
        );
    }
    delete_index_quietly(&name).await;
}
