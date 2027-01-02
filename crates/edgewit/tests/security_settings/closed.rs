//! `plugins.security.compliance.immutable_indices` and `plugins.security.protected_indices.*`.

use rstest::rstest;
use serde_json::{Value, json};

use crate::node::Node;

const IMMUTABLE: &str = "403 security_exception: Index is immutable";

/// The administrator too leaves it as it is.
#[rstest]
#[tokio::test]
async fn an_immutable_index_only_grows(#[values("admin", "wor1")] user: &str) {
    let node = Node::start().await;
    let none = Value::Null;
    let taken = "409 version_conflict_engine_exception: [1]: version conflict, document already exists (current version [1])";
    node.ok(user, "PUT /frozen1", &json!({"aliases": {"ice": {}}}))
        .await;
    let add = json!({"actions": [{"add": {"index": "frozen1", "alias": "x"}}]});
    let all = json!({"query": {"match_all": {}}});
    for (line, body, expected) in [
        ("PUT /frozen1/_doc/1?refresh=true", &json!({"a": 1}), "201"),
        ("POST /frozen1/_doc", &json!({"a": 2}), "201"),
        ("PUT /frozen1/_doc/1", &json!({"a": 2}), taken),
        ("PUT /ice/_doc/1", &json!({"a": 2}), taken),
        (
            "POST /frozen1/_update/1",
            &json!({"doc": {"a": 2}}),
            IMMUTABLE,
        ),
        (
            "POST /frozen1/_update/9",
            &json!({"doc": {"a": 2}, "doc_as_upsert": true}),
            IMMUTABLE,
        ),
        ("DELETE /frozen1/_doc/1", &none, IMMUTABLE),
        ("POST /frozen1/_delete_by_query", &all, IMMUTABLE),
        ("POST /frozen1/_update_by_query", &none, IMMUTABLE),
        ("POST /_aliases", &add, IMMUTABLE),
        ("PUT /frozen1/_alias/y", &none, IMMUTABLE),
        ("DELETE /frozen1/_alias/ice", &none, IMMUTABLE),
        ("POST /frozen1/_close", &none, IMMUTABLE),
        ("DELETE /frozen1", &none, IMMUTABLE),
        ("DELETE /fro*", &none, IMMUTABLE),
        (
            "PUT /frozen1/_settings",
            &json!({"index": {"number_of_replicas": 0}}),
            "200",
        ),
        (
            "PUT /frozen1/_mapping",
            &json!({"properties": {"z": {"type": "long"}}}),
            "200",
        ),
        ("POST /frozen1/_open", &none, "200"),
    ] {
        assert_eq!(node.said(user, line, body).await, expected, "{line}");
    }
    let bulk = json!(concat!(
        r#"{"index":{"_index":"frozen1","_id":"1"}}"#,
        "\n{\"a\":5}\n",
        r#"{"index":{"_index":"frozen1","_id":"2"}}"#,
        "\n{\"a\":5}\n",
        r#"{"delete":{"_index":"frozen1","_id":"1"}}"#,
        "\n",
        r#"{"update":{"_index":"frozen1","_id":"1"}}"#,
        "\n{\"doc\":{}}\n",
        r#"{"index":{"_index":"free","_id":"1"}}"#,
        "\n{}\n",
    ));
    let answer = node.ok(user, "POST /_bulk", &bulk).await;
    let items = answer["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| {
            let (verb, item) = item
                .as_object()
                .and_then(|item| item.iter().next())
                .expect("an item");
            format!("{verb} {}", item["status"])
        });
    assert_eq!(
        items.collect::<Vec<_>>(),
        [
            "create 409",
            "create 201",
            "delete 403",
            "update 403",
            "index 201"
        ]
    );
    let kept = node.ok(user, "GET /frozen1/_doc/1", &none).await;
    assert_eq!(kept["_source"], json!({"a": 1}));
}

/// Edgewit names the action that is missing, where OpenSearch names none.
#[tokio::test]
async fn a_protected_index_is_for_some_roles_only() {
    let node = Node::start().await.with_people().await;
    let nothing = Value::Null;
    node.ok("kim", "PUT /guard1", &json!({"aliases": {"door": {}}}))
        .await;
    node.ok("kim", "PUT /guard1/_doc/1?refresh=true", &json!({"a": 1}))
        .await;
    let add = json!({"actions": [{"add": {"index": "guard1", "alias": "x"}}]});
    let copy = json!({"source": {"index": "people"}, "dest": {"index": "guard1"}});
    let setting = json!({"index": {"number_of_replicas": 0}});
    let field = json!({"properties": {"z": {"type": "long"}}});
    for (line, body, action) in [
        ("PUT /guard1/_doc/2", &json!({}), "indices:data/write/index"),
        ("PUT /door/_doc/2", &json!({}), "indices:data/write/index"),
        ("PUT /guard7/_doc/2", &json!({}), "indices:data/write/index"),
        (
            "POST /guard1/_update/1",
            &json!({"doc": {"a": 2}}),
            "indices:data/write/update",
        ),
        (
            "DELETE /guard1/_doc/1",
            &nothing,
            "indices:data/write/delete",
        ),
        (
            "POST /guard1/_delete_by_query",
            &json!({"query": {"match_all": {}}}),
            "indices:data/write/delete/byquery",
        ),
        ("POST /_reindex", &copy, "indices:data/write/index"),
        (
            "PUT /guard1/_settings",
            &setting,
            "indices:admin/settings/update",
        ),
        (
            "PUT /_all/_settings",
            &setting,
            "indices:admin/settings/update",
        ),
        ("PUT /guard1/_mapping", &field, "indices:admin/mapping/put"),
        ("POST /_aliases", &add, "indices:admin/aliases"),
        (
            "DELETE /guard1/_alias/door",
            &nothing,
            "indices:admin/aliases",
        ),
        ("POST /guard1/_close", &nothing, "indices:admin/close"),
        ("DELETE /guard*", &nothing, "indices:admin/delete"),
    ] {
        for (user, groups) in [("admin", "[]"), ("wor1", "[]")] {
            let expected = format!(
                "403 security_exception: no permissions for [{action}] and User [name={user}, \
                 backend_roles={groups}, requestedTenant=null]"
            );
            assert_eq!(node.said(user, line, body).await, expected, "{line}");
        }
    }
    // Nobody else learns what is in it, but the index itself is no secret.
    assert_eq!(node.found("wor1", "guard1").await, Vec::<Value>::new());
    assert_eq!(node.found("wor1", "_all").await.len(), 3);
    assert_eq!(
        node.call("admin", "GET /guard1/_doc/1", &nothing).await.0,
        404
    );
    for line in [
        "POST /guard1/_refresh",
        "POST /guard1/_open",
        "PUT /guard2",
        "GET /guard1",
    ] {
        assert_eq!(node.said("wor1", line, &nothing).await, "200", "{line}");
    }
    assert_eq!(node.found("kim", "guard1").await, [json!({"a": 1})]);
    node.ok("kim", "POST /_reindex", &copy).await;
    node.ok("kim", "DELETE /guard*", &nothing).await;
}

#[tokio::test]
async fn neither_kind_of_index_is_restored_by_those_who_may_not_change_it() {
    let node = Node::start().await.with_people().await;
    let backups = node.dir.path().join("backups");
    let repository = json!({"type": "fs", "settings": {"location": backups}});
    node.ok("admin", "PUT /_snapshot/b", &repository).await;
    let snapshot = json!({"indices": "people", "include_global_state": false});
    node.ok(
        "admin",
        "PUT /_snapshot/b/s?wait_for_completion=true",
        &snapshot,
    )
    .await;
    let line = "POST /_snapshot/b/s/_restore?wait_for_completion=true";
    let named = |name: &str| json!({"rename_pattern": "people", "rename_replacement": name});

    assert_eq!(node.said("kim", line, &named("frozen1")).await, IMMUTABLE);
    assert_eq!(
        node.said("wor1", line, &named("guard1")).await,
        "403 security_exception: no permissions for [cluster:admin/snapshot/restore] and User [name=wor1, \
         backend_roles=[], requestedTenant=null]"
    );

    assert_eq!(node.said("wor1", line, &named("copy")).await, "200");
    assert_eq!(node.said("kim", line, &named("guard1")).await, "200");
    assert_eq!(node.found("kim", "guard1").await.len(), 3);
}
