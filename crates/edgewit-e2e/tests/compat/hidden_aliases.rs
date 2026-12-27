//! Aliases with `is_hidden`, which wildcards pass over, as OpenSearch 3.10.1 has them (ADR 0366).
//! <https://docs.opensearch.org/3.10/im-plugin/index-alias/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
};

/// Two indices with a document each, `ID-1` and `ID-2`, and aliases: `aID` of both and `.ID-dot` hidden, `cID` not.
async fn create() -> String {
    let id = unique_name("hidden-alias");
    for n in [1, 2] {
        let aliases = json!({
            format!("a{id}"): {"is_hidden": true},
            format!(".{id}-dot"): {"is_hidden": true},
            format!("c{id}"): {"is_hidden": false, "is_write_index": n == 1},
        });
        let body = json!({"settings": {"number_of_replicas": 0}, "aliases": aliases});
        ok("PUT", &format!("/{id}-{n}"), Some(&body.to_string())).await;
        let path = format!("/{id}-{n}/_doc/1?refresh=true");
        let (status, answer) = call("PUT", &path, Some(r#"{"n":1}"#)).await;
        assert_eq!(status, 201, "{answer}");
    }
    id
}

async fn delete(id: &str) {
    for n in [1, 2] {
        delete_index_quietly(&format!("{id}-{n}")).await;
    }
}

async fn answers(id: &str, requests: &[(&str, &str, Value)]) -> Value {
    let mut out = Vec::new();
    for (method, path, body) in requests {
        let body = (!body.is_null()).then(|| body.to_string().replace("ID", id));
        let (status, mut answer) = call(method, &path.replace("ID", id), body.as_deref()).await;
        if let Some(fields) = answer.as_object_mut() {
            fields.remove("_shards");
        }
        out.push(json!([format!("{method} {path}"), status.as_u16(), answer]));
    }
    let text = Value::from(out).to_string().replace(id, "ID");
    serde_json::from_str(&text).unwrap()
}

#[tokio::test]
async fn wildcards_pass_over_them_unless_they_ask_for_hidden_names() {
    let id = create().await;
    let requests = [
        "/aID/_count",
        "/aID*/_count",
        "/aID*/_count?expand_wildcards=open,hidden",
        "/aID*/_count?expand_wildcards=hidden",
        "/cID*/_count",
        "/.ID*/_count",
        "/.ID-dot/_count",
        "/ID-*,-aID/_count",
        "/_resolve/index/aID*",
        "/_resolve/index/aID*?expand_wildcards=all",
        "/_resolve/index/aID",
        "/_resolve/index/.ID*",
        "/aID*/_mapping?expand_wildcards=open",
        // These show aliases, hidden or not.
        "/_alias/aID*",
        "/ID-1/_alias/*,-cID",
        "/aID/_alias",
        "/aID*/_alias",
        "/_cat/aliases/*aID*,cID?h=alias,index,is_write_index&s=alias,index&format=json",
    ];
    let requests: Vec<_> = requests.map(|path| ("GET", path, Value::Null)).to_vec();
    let seen = answers(&id, &requests).await;
    delete(&id).await;
    assert_json_snapshot!("reached_by_wildcards", seen);
}

#[tokio::test]
async fn an_alias_is_hidden_on_all_its_indices_or_on_none() {
    let id = create().await;
    let add = |index: &str, hidden: Value| {
        let mut add = json!({"index": index, "alias": "bID"});
        if !hidden.is_null() {
            add["is_hidden"] = hidden;
        }
        json!({"add": add})
    };
    let hidden = |value: Value| json!({"is_hidden": value});
    let changed = answers(
        &id,
        &[
            ("PUT", "/ID-1/_alias/aID", json!({})),
            ("PUT", "/ID-1/_alias/aID", hidden(json!(false))),
            ("PUT", "/ID-1/_alias/bID", hidden(json!("x"))),
            ("PUT", "/ID-1/_alias/bID", hidden(json!(null))),
            (
                "POST",
                "/_aliases",
                json!({"actions": [add("ID-1", json!(true)), add("ID-2", json!(null))]}),
            ),
            (
                "POST",
                "/_aliases",
                json!({"actions": [add("ID-1", json!(true)), add("ID-2", json!(true))]}),
            ),
            // An error names several indices of the same kind in any order.
            ("DELETE", "/ID-2/_alias/aID", json!(null)),
            ("PUT", "/ID-3", json!({"aliases": {"aID": {}}})),
            ("GET", "/_alias/aID,bID", json!(null)),
            // Once it is gone from the other index, it can be shown again.
            ("DELETE", "/ID-2/_alias/b*", json!(null)),
            ("PUT", "/ID-1/_alias/bID", json!({})),
            ("GET", "/_alias/bID", json!(null)),
        ],
    )
    .await;
    delete(&id).await;
    assert_json_snapshot!("hidden_on_all_or_none", changed);
}
