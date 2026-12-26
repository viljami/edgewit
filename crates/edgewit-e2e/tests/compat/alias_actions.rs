//! What `POST /_aliases` says to actions that it cannot read, as OpenSearch 3.10.1 answers.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/alias/>

use serde_json::Value;

use crate::{
    call::{call, ok},
    index::delete_index_quietly,
    listed::none,
};

/// Bodies with OpenSearch's answer, which Edgewit's own tests read too.
const LIST: &str = include_str!("../../../edgewit-core/src/alias/entry/read.json");

/// The index in the list. It has the same name in every run, because the errors name places behind it.
const INDEX: &str = "target";

fn told(error: &Value) -> String {
    let at = error
        .get("line")
        .map_or_else(String::new, |line| format!("@{line}:{}", error["col"]));
    let text = |key: &str| error[key].as_str().unwrap();
    let told = format!("{}{at} {}", text("type"), text("reason"));
    match error.get("caused_by") {
        Some(cause) => format!("{told} <- {}", self::told(cause)),
        None => told,
    }
}

#[tokio::test]
async fn actions_are_read_as_listed() {
    let list: Vec<[String; 2]> = serde_json::from_str(LIST).unwrap();
    let path = format!("/{INDEX}");
    let taken_back = format!("{path}/_alias/*");
    delete_index_quietly(INDEX).await;
    ok("PUT", &path, None).await;
    let mut others = Vec::new();
    for [body, expected] in &list {
        let (status, answer) = call("POST", "/_aliases", Some(body)).await;
        let found = if status.is_success() {
            ok("DELETE", &taken_back, None).await;
            "ok".to_owned()
        } else {
            told(&answer["error"])
        };
        if found != *expected {
            others.push(format!("{body}\n  {expected}\n  {found}"));
        }
    }
    delete_index_quietly(INDEX).await;
    none(&others);
}
