//! Writes that bring a `version` from another system, `op_type` and `require_alias`, in a document's URL, `_bulk` and
//! `_reindex`.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/index-document/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
    listed::none,
};

/// Requests in their order, each with what OpenSearch 3.10.1 answered. `IDX` stands for the index: `IDX-alias` is its alias,
/// `IDX-copy` another index and `IDX-none` is missing.
const LIST: &str = include_str!("write_versions.json");

/// An error without the place that Java's parser adds.
fn failed(error: &Value) -> String {
    let text = |name: &str| error[name].as_str().unwrap_or_default().to_owned();
    let index = match error.get("index") {
        Some(index) => format!(" [{}]", index.as_str().unwrap()),
        None => String::new(),
    };
    let reason = text("reason");
    let reason = reason.split("\n at [").next().unwrap();
    format!("{} {reason}{index}", text("type"))
}

/// One item of a `_bulk`.
fn item(item: &Value) -> String {
    let (action, item) = item.as_object().unwrap().iter().next().unwrap();
    let outcome = match item.get("error") {
        Some(error) => failed(error),
        None => format!("{} {}", item["result"].as_str().unwrap(), item["_version"]),
    };
    format!("{action} {} {outcome}", item["status"])
}

fn told(status: u16, answer: &Value) -> String {
    if let Some(error) = answer.get("error") {
        return format!("{status} {}", failed(error));
    }
    if let Some(items) = answer.get("items").and_then(Value::as_array) {
        let items: Vec<String> = items.iter().map(item).collect();
        return format!("{status} {}", items.join(" | "));
    }
    if let Some(conflicts) = answer.get("version_conflicts") {
        let (created, updated) = (&answer["created"], &answer["updated"]);
        return format!("{status} created {created}, updated {updated}, conflicts {conflicts}");
    }
    match (answer.get("result"), answer.get("_version")) {
        (Some(result), Some(version)) => format!("{status} {} {version}", result.as_str().unwrap()),
        (None, Some(version)) => format!("{status} {version}"),
        _ => status.to_string(),
    }
}

#[rstest]
#[tokio::test]
async fn writes_are_answered_as_listed() {
    let name = unique_name("write-versions");
    let settings = json!({"number_of_shards": 1, "number_of_replicas": 0});
    let mut aliased = json!({"settings": settings});
    let copy = aliased.clone();
    aliased["aliases"] = json!({format!("{name}-alias"): {}});
    put_index(&name, Some(&aliased)).await;
    put_index(&format!("{name}-copy"), Some(&copy)).await;

    let list: Vec<(String, String, Option<String>, String)> = serde_json::from_str(LIST).unwrap();
    let mut others = Vec::new();
    for (method, path, body, expected) in list {
        let sent = body.map(|body| body.replace("IDX", &name));
        let (status, answer) = call(&method, &path.replace("IDX", &name), sent.as_deref()).await;
        let found = told(status.as_u16(), &answer).replace(&name, "IDX");
        if found != expected {
            others.push(format!("{method} {path} {sent:?}\n  {expected}\n  {found}"));
        }
    }
    for index in [name.clone(), format!("{name}-copy")] {
        delete_index_quietly(&index).await;
    }
    none(&others);
}
