//! What a read of one document takes besides its id, and `GET /{index}/_source/{id}`, the document alone.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/get-documents/>

use insta::assert_json_snapshot;
use serde_json::json;

use crate::transcript::Transcript;

/// An index of one document, `1`, and of `2` with the custom routing `x`.
async fn two_documents(name: &str) -> Transcript {
    let index = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0, "refresh_interval": -1},
        "mappings": {"properties": {"t": {"type": "text"}, "k": {"type": "keyword"}, "n": {"type": "long"}}},
    });
    let mut t = Transcript::create(name, &index).await;
    let one = r#"{"t":"one two","k":"a","n":1,"o":{"a":1,"b":{"c":2,"d":3}}}"#;
    t.send("PUT", "/{index}/_doc/1", Some(one)).await;
    t.send(
        "PUT",
        "/{index}/_doc/2?routing=x",
        Some(r#"{"k":"b","n":2}"#),
    )
    .await;
    t
}

#[tokio::test]
async fn a_read_shows_the_parts_of_the_source_it_asks_for() {
    let mut t = two_documents("reads-source").await;
    for parameters in [
        "_source=k",
        "_source=k,o.b.*",
        "_source=true",
        "_source=",
        "_source=false",
        "_source=none",
        "_source=true&_source_excludes=o,t",
        "_source_includes=o&_source_excludes=o.b.c",
        "_source_includes=k&_source_excludes=k",
        "stored_fields=k",
        "stored_fields=k&_source=true",
        "stored_fields=_source",
        "stored_fields=_none_",
    ] {
        t.send("GET", &format!("/{{index}}/_doc/1?{parameters}"), None)
            .await;
    }
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn a_read_of_the_source_alone() {
    let mut t = two_documents("source-alone").await;
    for (method, rest) in [
        ("GET", "1"),
        ("HEAD", "1"),
        ("GET", "2"),
        ("GET", "2?routing=x"),
        ("HEAD", "2"),
        ("HEAD", "2?routing=x"),
        ("GET", "9"),
        ("HEAD", "9"),
        ("GET", "1?_source=k"),
        ("GET", "1?_source_includes=o.b.c,n"),
        ("GET", "1?_source_excludes=o,t"),
        ("GET", "1?_source_includes=none"),
        ("GET", "1?_source_includes=k&_source_excludes=k"),
        ("GET", "1?_source=false"),
        ("HEAD", "1?_source=false"),
        ("GET", "1?filter_path=k"),
        ("GET", "1?version=1"),
        ("GET", "1?stored_fields=k"),
        ("GET", "1?preference=_bogus"),
        ("GET", "1?realtime=maybe"),
    ] {
        t.send(method, &format!("/{{index}}/_source/{rest}"), None)
            .await;
    }
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn a_read_may_leave_out_what_no_refresh_has_shown() {
    let mut t = two_documents("reads-realtime").await;
    for rest in [
        "_doc/1",
        "_doc/1?realtime=false",
        "_source/1?realtime=false",
        "_doc/1?realtime=false&refresh=true",
        "_source/1?realtime=false",
    ] {
        t.send("GET", &format!("/{{index}}/{rest}"), None).await;
    }
    t.send("PUT", "/{index}/_doc/1", Some(r#"{"k":"new"}"#))
        .await;
    t.send("GET", "/{index}/_doc/1?realtime=false", None).await;
    t.send("DELETE", "/{index}/_doc/1", None).await;
    t.send("GET", "/{index}/_doc/1?realtime=false", None).await;
    t.send("GET", "/{index}/_doc/1", None).await;
    t.send(
        "GET",
        "/{index}/_source/1?refresh=true&realtime=false",
        None,
    )
    .await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn a_read_of_a_version_the_document_does_not_have_conflicts() {
    let mut t = two_documents("reads-version").await;
    for parameters in [
        "version=1",
        "version=5",
        "version=5&version_type=internal",
        "version=0&version_type=external",
        "version=1&version_type=external",
        "version=5&version_type=external_gte",
        "version_type=external",
        "version=-3",
        "version=0",
    ] {
        t.send("GET", &format!("/{{index}}/_doc/1?{parameters}"), None)
            .await;
    }
    t.send("HEAD", "/{index}/_doc/1?version=5", None).await;
    t.send("GET", "/{index}/_doc/9?version=5", None).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn a_read_refuses_values_no_parameter_takes() {
    let mut t = two_documents("reads-refused").await;
    for parameters in [
        "version=x",
        "version=1&version_type=x",
        "realtime=x",
        "refresh=wait_for",
        "preference=_bogus",
        "stored_fields=_none_,k",
        "bogus=1",
    ] {
        t.send("GET", &format!("/{{index}}/_doc/1?{parameters}"), None)
            .await;
    }
    t.send("HEAD", "/{index}/_doc/1?version=x", None).await;
    t.send("GET", "/{index}-none/_doc/1?version=x", None).await;
    t.send("GET", "/{index}-none/_source/1", None).await;
    t.send("HEAD", "/{index}-none/_source/1", None).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn an_entry_of_mget_takes_what_a_read_takes() {
    let mut t = two_documents("reads-mget").await;
    let entries = [
        r#"{"_id":"1","stored_fields":"k"}"#,
        r#"{"_id":"1","stored_fields":["k"],"_source":"k"}"#,
        r#"{"_id":"1","stored_fields":["_source"]}"#,
        r#"{"_id":"1","version":1}"#,
        r#"{"_id":"1","version":"5"}"#,
        r#"{"_id":"1","version":0,"version_type":"external"}"#,
        r#"{"_id":"9","version":4}"#,
    ];
    let body = format!(r#"{{"docs":[{}]}}"#, entries.join(","));
    t.send("POST", "/{index}/_mget", Some(&body)).await;
    let ids = r#"{"ids":["1"]}"#;
    for parameters in [
        "stored_fields=k",
        "stored_fields=k&_source_includes=k",
        "realtime=false",
        "refresh=true&realtime=false",
        "_source_includes=k&_source_excludes=k",
        "preference=_bogus",
    ] {
        t.send("GET", &format!("/{{index}}/_mget?{parameters}"), Some(ids))
            .await;
    }
    let unknown = r#"{"docs":[{"_id":"1","version_type":"x"}]}"#;
    t.send("POST", "/{index}/_mget", Some(unknown)).await;
    assert_json_snapshot!(t.finish().await);
}

/// An answer says where its document is, and an error says why, whatever `filter_path` keeps.
#[tokio::test]
async fn filter_path_leaves_errors_whole() {
    let mut t = two_documents("reads-filtered").await;
    for path in [
        "/{index}/_doc/9?filter_path=_id",
        "/{index}/_source/9?filter_path=error.type",
        "/{index}-none/_doc/1?filter_path=status",
        "/{index}/_search?size=-4&filter_path=hits",
        "/_cluster/health/{index}-none?timeout=1ms&filter_path=status",
    ] {
        t.send("GET", path, None).await;
    }
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn the_location_of_a_new_document_has_its_routing() {
    let mut t = two_documents("reads-location").await;
    let alias = r#"{"actions":[{"add":{"index":"{index}","alias":"{index}-x","routing":"x"}}]}"#;
    t.send("POST", "/_aliases", Some(alias)).await;
    let upsert = r#"{"doc":{"k":"a"},"doc_as_upsert":true}"#;
    for (method, path, body) in [
        ("PUT", "/{index}-x/_doc/3", r#"{"k":"a"}"#),
        (
            "PUT",
            "/{index}/_create/4?routing=a%2Fb%20c",
            r#"{"k":"a"}"#,
        ),
        ("PUT", "/{index}/_doc/5?routing=", r#"{"k":"a"}"#),
        ("POST", "/{index}/_update/6?routing=y", upsert),
        ("POST", "/{index}-x/_update/7", upsert),
    ] {
        t.send(method, path, Some(body)).await;
    }
    assert_json_snapshot!(t.finish().await);
}
