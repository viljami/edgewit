//! `POST /_bulk` and `POST /{index}/_bulk`: NDJSON actions with per-item results.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/bulk/>
//!
//! Every transcript redacts `took` (time) and generated ids. Writes to a missing index are Edgewit-only: the oracle
//! creates indices automatically.

use insta::assert_json_snapshot;

use crate::{documents::strict_index, transcript::Transcript};

/// NDJSON lines joined, with the final newline the format requires.
fn ndjson(lines: &[&str]) -> String {
    let mut body = lines.join("\n");
    body.push('\n');
    body
}

#[tokio::test]
async fn bulk_runs_every_action_and_reports_each_item() {
    let mut t = Transcript::create("bulk-actions", &strict_index()).await;
    t.send("PUT", "/{index}/_doc/old", Some(r#"{"title":"old"}"#))
        .await;
    let body = ndjson(&[
        r#"{"index":{"_id":"1"}}"#,
        r#"{"title":"a","n":1}"#,
        r#"{"create":{"_id":"2"}}"#,
        r#"{"title":"b"}"#,
        r#"{"create":{"_id":"old"}}"#,
        r#"{"title":"dup"}"#,
        r#"{"update":{"_id":"1"}}"#,
        r#"{"doc":{"n":2}}"#,
        r#"{"update":{"_id":"1"}}"#,
        r#"{"doc":{"n":2}}"#,
        r#"{"update":{"_id":"missing"}}"#,
        r#"{"doc":{"n":3}}"#,
        r#"{"update":{"_id":"3"}}"#,
        r#"{"doc":{"title":"c"},"doc_as_upsert":true}"#,
        r#"{"delete":{"_id":"old"}}"#,
        r#"{"delete":{"_id":"never"}}"#,
        r#"{"index":{"_id":"4"}}"#,
        r#"{"extra":1}"#,
        r#"{"index":{"_id":"5"}}"#,
        r#"{"n":"abc"}"#,
        r#"{"index":{"_id":"1"}}"#,
        r#"{"title":"a2"}"#,
    ]);
    t.send("POST", "/{index}/_bulk", Some(&body)).await;
    for id in ["1", "2", "3", "old", "4"] {
        t.send("GET", &format!("/{{index}}/_doc/{id}"), None).await;
    }
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn bulk_takes_the_index_from_the_path_or_each_action() {
    let mut t = Transcript::create("bulk-targets", &strict_index()).await;
    let body = ndjson(&[
        r#"{"index":{"_index":"{index}","_id":"1"}}"#,
        r#"{"title":"a"}"#,
        r#"{"delete":{"_index":"{index}","_id":"1"}}"#,
    ]);
    t.send("POST", "/_bulk", Some(&body)).await;
    let body = ndjson(&[
        r#"{"index":{"_id":"2"}}"#,
        r#"{"title":"b"}"#,
        r#"{"index":{}}"#,
        r#"{"title":"generated"}"#,
    ]);
    t.send("POST", "/{index}/_bulk?refresh=true", Some(&body))
        .await;
    let body = ndjson(&[r#"{"index":{"_id":"3"}}"#, r#"{"title":"c"}"#]);
    t.send("PUT", "/{index}/_bulk?refresh=wait_for", Some(&body))
        .await;
    assert_json_snapshot!(t.finish().await, {
        "[].body.took" => "[took]",
        "[1].body.items[1].index._id" => "[id]",
    });
}

#[tokio::test]
async fn bulk_refuses_malformed_requests() {
    let mut t = Transcript::create("bulk-errors", &strict_index()).await;
    let cases: [&str; 8] = [
        "",
        "{\"index\":{\"_id\":\"1\"}}\n{\"title\":\"a\"}",
        "{\"bogus\":{\"_id\":\"1\"}}\n{\"title\":\"a\"}\n",
        "{\"index\":{\"_id\":\"1\",\"unknown\":1}}\n{\"title\":\"a\"}\n",
        "{\"index\":{\"_id\":\"1\"}}\n",
        "{\"index\":{\"_id\":\"1\"},\"delete\":{\"_id\":\"2\"}}\n{\"title\":\"a\"}\n",
        "{\"update\":{\"_id\":\"1\"}}\n{\"script\":\"ctx._source.n = 1\",\"unknown\":1}\n",
        "[1]\n",
    ];
    for body in cases {
        t.send("POST", "/{index}/_bulk", Some(body)).await;
    }
    let no_index = "{\"index\":{\"_id\":\"1\"}}\n{\"title\":\"a\"}\n";
    t.send("POST", "/_bulk", Some(no_index)).await;
    t.send("POST", "/{index}/_bulk?unknown=1", Some(no_index))
        .await;
    t.send("POST", "/{index}/_bulk?refresh=bogus", Some(no_index))
        .await;
    t.send("GET", "/{index}/_doc/1", None).await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn bulk_items_report_bad_documents() {
    let _settings = crate::cluster_settings::lock().await;
    let mut t = Transcript::create("bulk-items", &strict_index()).await;
    t.send("PUT", "/{index}/_doc/1", Some(r#"{"title":"a"}"#))
        .await;
    for lines in [
        &[
            r#"{"index":{"_id":"2"}}"#,
            "[1]",
            r#"{"index":{"_id":"3"}}"#,
            r#"{"title":"c"}"#,
        ][..],
        &[
            r#"{"index":{"_id":"2"}}"#,
            "{not json",
            r#"{"index":{"_id":"3"}}"#,
            r#"{"title":"c"}"#,
        ][..],
        &[
            r#"{"index":{"_id":"6"}}"#,
            r#"{"meta":"flat"}"#,
            r#"{"create":{}}"#,
            r#"{"title":"no id"}"#,
        ][..],
        &[r#"{"update":{"_id":"1"}}"#, r#"{"upsert":{"title":"u"}}"#][..],
        &[r#"{"update":{}}"#, r#"{"doc":{"title":"u"}}"#][..],
        &[r#"{"delete":{}}"#][..],
        &[r#"{"delete":{"_id":"1"}}"#, r#"{"title":"a"}"#][..],
        &[
            r#"{"index":{"_index":"_bad","_id":"1"}}"#,
            r#"{"title":"a"}"#,
        ][..],
        &[
            r#"{"index":{"_id":"7"}}"#,
            "",
            r#"{"index":{"_id":"8"}}"#,
            r#"{"title":"h"}"#,
        ][..],
        &["", r#"{"index":{"_id":"9"}}"#, r#"{"title":"i"}"#][..],
    ] {
        t.send("POST", "/{index}/_bulk", Some(&ndjson(lines))).await;
    }
    let long_id = "x".repeat(513);
    let action = format!(r#"{{"index":{{"_id":"{long_id}"}}}}"#);
    let body = ndjson(&[
        r#"{"index":{"_id":"10"}}"#,
        r#"{"title":"j"}"#,
        &action,
        r#"{"title":"a"}"#,
    ]);
    t.send("POST", "/{index}/_bulk", Some(&body)).await;
    t.send("GET", "/{index}/_doc/10", None).await;
    assert_json_snapshot!(t.finish().await, {
        "[].body.took" => "[took]",
        "[3].body.items[1].create._id" => "[id]",
    });
}

#[tokio::test]
async fn bulk_accepts_a_timeout() {
    let mut t = Transcript::create("bulk-timeout", &strict_index()).await;
    let body = ndjson(&[r#"{"index":{"_id":"1"}}"#, r#"{"title":"a"}"#]);
    t.send("POST", "/{index}/_bulk?timeout=60s", Some(&body))
        .await;
    let body = ndjson(&[
        r#"{"index":{"_index":"{index}","_id":"2"}}"#,
        r#"{"title":"b"}"#,
    ]);
    t.send("POST", "/_bulk?timeout=1m&refresh=true", Some(&body))
        .await;
    for timeout in ["5S", "0", "-1", "bogus", "10", "1.5s", "-5s", ""] {
        t.send(
            "POST",
            &format!("/{{index}}/_bulk?timeout={timeout}"),
            Some(&body),
        )
        .await;
    }
    t.send("GET", "/{index}/_doc/2", None).await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}
