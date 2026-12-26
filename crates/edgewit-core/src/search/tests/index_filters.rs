//! Which indices may have a document that a query matches, against what OpenSearch 3.10.1 answered. The compat tests ask
//! OpenSearch the same list again.

use super::*;
use crate::search::{
    can_match::{Known, can_match},
    validate::of_body,
};

/// Indices with their documents, and queries with the indices that `_field_caps` keeps for them as an `index_filter`, or
/// the error.
const LIST: &str = include_str!("index_filters.json");

fn index(list: &Value) -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&list["mappings"]).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, document) in list["documents"].as_array().unwrap().iter().enumerate() {
        items.put(&id.to_string(), document);
    }
    items.engine.refresh("items").unwrap();
    items
}

/// Whether a search with `query` finds something; `None` when it fails.
fn finds(items: &Items, query: &Value) -> Option<bool> {
    let node = json_tree::parse(&json!({"query": query}).to_string()).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();
    let found = search(&items.targets(), &request).ok()?;
    Some(!found.hits.is_empty())
}

fn is_kept(items: &Items, name: &str, query: &Query) -> bool {
    let mut meta = items.engine.catalog().get("items").unwrap();
    name.clone_into(&mut meta.name);
    let mut known = Known::new();
    loop {
        let asked = match can_match(query, &meta, &known) {
            Ok(found) => return found,
            Err(asked) => asked,
        };
        let Some(found) = finds(items, &asked) else {
            return false;
        };
        known.push((asked, found));
    }
}

#[rstest]
fn the_answers_of_opensearch() {
    let list: Value = serde_json::from_str(LIST).unwrap();
    let indices = [("a", "ifgen-a"), ("b", "ifgen-b")]
        .map(|(key, name)| (key, name, index(&list["indices"][key])));
    let mut others = Vec::new();
    for case in list["answers"].as_array().unwrap() {
        let text = case[0].to_string();
        let text = text.replace("<a>", "ifgen-a").replace("<b>", "ifgen-b");
        let node = json_tree::parse(&text).unwrap();
        let found = match query::parse(&node).map_err(of_body) {
            Ok(query) => indices
                .iter()
                .filter(|(_, name, items)| is_kept(items, name, &query))
                .map(|(key, ..)| *key)
                .collect(),
            Err(error) => {
                let kind = error.kind.as_str();
                json!([kind, kind, error.reason])
            }
        };
        if found != case[1] {
            others.push(format!("{text}\n  {}\n  {found}", case[1]));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

#[rstest]
#[case::unmapped(json!({"range": {"zz": {"gte": 1}}}))]
#[case::a_number(json!({"range": {"o.x": {"gte": 1}}}))]
#[case::nothing_of_a_bool(json!({"bool": {"must": [{"term": {"zz": 1}}, {"range": {"at": {"gte": "2024"}}}]}}))]
fn only_dates_are_asked_for(#[case] query: Value) {
    let list: Value = serde_json::from_str(LIST).unwrap();
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&list["indices"]["a"]["mappings"]).unwrap();
    let query = query::parse(&json_tree::parse(&query.to_string()).unwrap()).unwrap();
    assert!(can_match(&query, &meta, &Known::new()).is_ok());
}
