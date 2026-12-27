//! What an item of `fields` and `docvalue_fields` may be, in a search, `top_hits`, `inner_hits` and `collapse`.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/retrieve-specific-fields/>

use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// Edgewit's own tests hold its searches against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/search/fetch_fields/spec/items.json");

/// An `error` with its causes: the type, the place and the reason of each.
fn told(error: &Value) -> String {
    let text = |name: &str| error[name].as_str().unwrap();
    let place = error
        .get("line")
        .map(|line| format!("@{line}:{}", error["col"]));
    let told = format!(
        "{}{} {}",
        text("type"),
        place.unwrap_or_default(),
        text("reason")
    );
    match error.get("caused_by") {
        Some(cause) => format!("{told} <- {}", self::told(cause)),
        None => told,
    }
}

#[tokio::test]
async fn items_are_read_as_listed() {
    let name = unique_name("field-items");
    let number = json!({"type": "long"});
    let fields = json!({
        "n": number,
        "k": {"type": "keyword"},
        "o": {"type": "nested", "properties": {"n": number}},
    });
    put_index(&name, Some(&json!({"mappings": {"properties": fields}}))).await;
    let document = json!({"n": 1, "k": "x", "o": {"n": 1}}).to_string();
    let path = format!("/{name}/_doc/1?refresh=true");
    let (status, answer) = call("PUT", &path, Some(&document)).await;
    assert_eq!(status, 201, "{answer}");
    let list: Vec<[String; 2]> = serde_json::from_str(LIST).unwrap();
    let mut others = Vec::new();
    for [body, expected] in &list {
        let (_, answer) = call("POST", &format!("/{name}/_search"), Some(body)).await;
        let found = answer.get("error").map_or_else(|| "ok".to_owned(), told);
        if found != *expected {
            others.push(format!("{body}\n  {expected}\n  {found}"));
        }
    }
    delete_index_quietly(&name).await;
    assert!(others.is_empty(), "{}", others.join("\n"));
}
