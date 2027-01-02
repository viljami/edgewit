//! How far `dls`, `fls` and `masked_fields` reach: `plugins.security.dfm_empty_overrides_all` and
//! `plugins.security.dls.write_blocked`, and who may change them.

use rstest::rstest;
use serde_json::{Value, json};

use crate::node::Node;

const LIFTS: &str = "plugins.security.dfm_empty_overrides_all";
const BLOCKS: &str = "plugins.security.dls.write_blocked";

#[tokio::test]
async fn a_role_that_hides_nothing_lifts_what_another_hides_when_set() {
    let node = Node::start().await.with_people().await;
    let all = json!([
        {"name": "ada", "team": "red", "pay": 0},
        {"name": "bo", "team": "blue", "pay": 1},
        {"name": "cy", "team": "red", "pay": 2},
    ]);
    let hidden = node.found("ann", "people").await;
    assert_eq!(hidden.len(), 2);
    assert_ne!(hidden[0]["name"], "ada");
    assert_eq!(hidden[0]["pay"], Value::Null);
    assert_eq!(node.found("bob", "people").await, hidden);

    node.set(LIFTS, &json!(true)).await;

    assert_eq!(json!(node.found("bob", "people").await), all);
    assert_eq!(node.found("ann", "people").await, hidden);
    let node = node.restart().await;
    assert_eq!(json!(node.found("bob", "people").await), all);
    node.set(LIFTS, &Value::Null).await;
    assert_eq!(node.found("bob", "people").await, hidden);
}

/// OpenSearch answers 500 to these, and fails all items of a shard with the text of the first.
#[tokio::test]
async fn who_sees_some_of_an_index_does_not_write_to_it_when_set() {
    let node = Node::start().await.with_people().await;
    let document = json!({"team": "red"});
    let bulk = json!(concat!(
        r#"{"index":{"_index":"people","_id":"5"}}"#,
        "\n{}\n",
        r#"{"create":{"_index":"people","_id":"6"}}"#,
        "\n{}\n",
        r#"{"delete":{"_index":"people","_id":"0"}}"#,
        "\n",
        r#"{"update":{"_index":"people","_id":"0"}}"#,
        "\n{\"doc\":{}}\n",
        r#"{"index":{"_index":"copy","_id":"5"}}"#,
        "\n{}\n",
    ));
    let copy = json!({"source": {"index": "copy"}, "dest": {"index": "people"}});
    let writes = [
        ("PUT /people/_doc/4", &document, "IndexRequest"),
        ("POST /people/_doc", &document, "IndexRequest"),
        ("PUT /people/_create/7", &document, "IndexRequest"),
        ("DELETE /people/_doc/4", &Value::Null, "DeleteRequest"),
        (
            "POST /people/_delete_by_query",
            &json!({"query": {"term": {"team": "none"}}}),
            "DeleteRequest",
        ),
        ("POST /_reindex", &copy, "IndexRequest"),
    ];
    node.ok("ann", "PUT /copy", &Value::Null).await;
    for (line, body, _) in writes {
        node.ok("ann", line, body).await;
    }

    node.set(BLOCKS, &json!(true)).await;

    for (line, body, kind) in writes {
        let refused = format!(
            "403 security_exception: {kind} is not supported when FLS or DLS or Fieldmasking is activated"
        );
        assert_eq!(node.said("ann", line, body).await, refused, "{line}");
    }
    let answer = node.ok("ann", "POST /_bulk", &bulk).await;
    let items = answer["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| {
            let (_, item) = item
                .as_object()
                .and_then(|item| item.iter().next())
                .expect("an item");
            let reason = item["error"]["reason"].as_str().unwrap_or("done");
            format!(
                "{} {}",
                item["status"],
                reason.split(' ').next().unwrap_or_default()
            )
        });
    assert_eq!(
        items.collect::<Vec<_>>(),
        [
            "403 IndexRequest",
            "403 IndexRequest",
            "403 DeleteRequest",
            "403 Update",
            "201 done"
        ]
    );
    // Others write, and reading goes on.
    node.ok("wor1", "PUT /people/_doc/4", &document).await;
    node.ok("ann", "GET /people/_count", &Value::Null).await;
    node.set(LIFTS, &json!(true)).await;
    node.ok("wor1", "PUT /people/_doc/4", &document).await;
}

#[rstest]
#[case::by_name(json!({"persistent": {LIFTS: true}}))]
#[case::for_a_while(json!({"transient": {BLOCKS: null}}))]
#[case::nested(json!({"persistent": {"plugins": {"security.dls": {"write_blocked": true}}}}))]
#[case::by_a_pattern(json!({"persistent": {"plugins.sec*": null}}))]
#[case::among_others(json!({"persistent": {"search.max_buckets": 9}, "transient": {BLOCKS: true}}))]
#[tokio::test]
async fn only_those_with_access_to_the_security_api_change_them(#[case] body: Value) {
    let node = Node::start().await;
    let line = "PUT /_cluster/settings";

    assert_eq!(
        node.said("wor1", line, &body).await,
        "403 security_exception: User wor1 does not have permission to update sensitive cluster settings"
    );

    let settings = node
        .ok("admin", "GET /_cluster/settings", &Value::Null)
        .await;
    assert_eq!(settings, json!({"persistent": {}, "transient": {}}));
    node.ok(
        "wor1",
        line,
        &json!({"persistent": {"search.max_buckets": 9}}),
    )
    .await;
    node.ok("admin", line, &body).await;
    assert_eq!(
        node.said("admin", line, &json!({"persistent": {LIFTS: "zz"}}))
            .await,
        "400 illegal_argument_exception: Failed to parse value [zz] as only [true] or [false] are allowed."
    );
}
