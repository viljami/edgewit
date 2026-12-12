//! Refresh: the `refresh` parameter of document writes and `POST /{index}/_refresh`.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/refresh/>

use insta::assert_json_snapshot;

use crate::{documents::strict_index, transcript::Transcript};

#[tokio::test]
async fn writes_take_a_refresh_parameter() {
    let mut t = Transcript::create("docs-refresh", &strict_index()).await;
    for refresh in ["true", "", "wait_for", "false", "bogus"] {
        t.send(
            "PUT",
            &format!("/{{index}}/_doc/1?refresh={refresh}"),
            Some(r#"{"title":"a"}"#),
        )
        .await;
    }
    t.send(
        "POST",
        "/{index}/_update/1?refresh=true",
        Some(r#"{"doc":{"title":"b"}}"#),
    )
    .await;
    t.send(
        "PUT",
        "/{index}/_create/2?refresh=wait_for",
        Some(r#"{"title":"c"}"#),
    )
    .await;
    t.send("DELETE", "/{index}/_doc/2?refresh=true", None).await;
    t.send("PUT", "/{index}/_doc/1?unknown=1", Some(r#"{"title":"a"}"#))
        .await;
    t.send("GET", "/{index}/_doc/1?unknown=1", None).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn refresh_api_reports_shards() {
    let mut t = Transcript::create("docs-refresh-api", &strict_index()).await;
    t.send("POST", "/{index}/_refresh", None).await;
    t.send("GET", "/{index}/_refresh", None).await;
    t.send("POST", "/{index}-missing/_refresh", None).await;
    t.send("POST", "/{index}*/_refresh", None).await;
    assert_json_snapshot!(t.finish().await);
}

/// `/_refresh` without an index refreshes every index. The shard counts depend on what else exists (the oracle has
/// system indices, other tests run in parallel), so they are checked and then replaced by `[count]`.
#[tokio::test]
async fn refresh_without_an_index_covers_every_index() {
    let mut t = Transcript::create("docs-refresh-all", &strict_index()).await;
    t.send("PUT", "/{index}/_doc/1", Some(r#"{"title":"a"}"#))
        .await;
    for method in ["POST", "GET"] {
        let body = t.send(method, "/_refresh", None).await;
        let shards = &body["_shards"];
        let successful = shards["successful"].as_u64().expect("successful");
        let total = shards["total"].as_u64().expect("total");
        assert!(successful >= 1 && total >= successful, "{method}: {body}");
    }
    t.send("GET", "/{index}/_count", None).await;
    t.send("POST", "/_refresh?bogus=1", None).await;
    t.send("PUT", "/_refresh", None).await;
    t.send("DELETE", "/_refresh", None).await;
    let mut steps = t.finish().await;
    for step in steps
        .as_array_mut()
        .expect("steps")
        .iter_mut()
        .skip(1)
        .take(2)
    {
        for count in ["total", "successful"] {
            step["body"]["_shards"][count] = "[count]".into();
        }
    }
    assert_json_snapshot!(steps);
}
