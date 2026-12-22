use edgewit_security::action::Body;
use serde_json::{Value, json};

use super::{item_indices, rewrite_items};

const BULK: &str = concat!(
    r#"{"index":{"_index":".kibana","_id":"a"}}"#,
    "\n",
    r#"{"title":"_index .kibana in a source stays"}"#,
    "\n",
    r#"{"delete":{"_index":".kibana","_id":"b"}}"#,
    "\n",
    r#"{"update":{"_id":"c"}}"#,
    "\n",
    r#"{"doc":{"n":1}}"#,
    "\n",
);

#[test]
fn bulk_items_name_their_index_or_the_paths() {
    let body = Body::Bulk {
        default_index: Some("logs".to_owned()),
    };

    assert_eq!(
        item_indices(Some(&body), BULK.as_bytes()),
        [".kibana", ".kibana", "logs"]
    );
}

#[test]
fn bulk_actions_on_the_dashboards_index_go_to_the_tenant() {
    let rewritten = rewrite_items("/_bulk", BULK.as_bytes(), ".kibana", ".kibana_1_hr");
    let lines: Vec<Value> = String::from_utf8(rewritten)
        .expect("utf-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("json"))
        .collect();

    assert_eq!(
        lines[0],
        json!({"index": {"_index": ".kibana_1_hr", "_id": "a"}})
    );
    assert_eq!(
        lines[1],
        json!({"title": "_index .kibana in a source stays"})
    );
    assert_eq!(
        lines[2],
        json!({"delete": {"_index": ".kibana_1_hr", "_id": "b"}})
    );
    assert_eq!(lines[3], json!({"update": {"_id": "c"}}));
}

#[test]
fn mget_docs_on_the_dashboards_index_go_to_the_tenant() {
    let body = json!({"docs": [{"_index": ".kibana", "_id": "a"}, {"_index": "logs", "_id": "b"}]});

    let rewritten = rewrite_items(
        "/_mget",
        body.to_string().as_bytes(),
        ".kibana",
        ".kibana_1_hr",
    );

    assert_eq!(
        serde_json::from_slice::<Value>(&rewritten).expect("json"),
        json!({"docs": [{"_index": ".kibana_1_hr", "_id": "a"}, {"_index": "logs", "_id": "b"}]})
    );
}

#[test]
fn a_body_that_is_not_an_object_is_left_alone() {
    assert_eq!(
        rewrite_items("/_mget", b"[1]", ".kibana", ".kibana_1_hr"),
        b"[1]"
    );
}
