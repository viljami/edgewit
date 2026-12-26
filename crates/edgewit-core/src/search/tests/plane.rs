//! `xy_point` and `xy_shape` fields and the queries on them (ADR 0298), held against OpenSearch's answers. The compat test
//! (`xy_fields.rs`) holds both against the same list, errors included.

use serde_json::{Map, Value, json};

use super::{IndexMeta, Items, open};
use crate::{
    document::{Rules, check},
    mapping::{MappingUpdate, Mappings},
};

const LIST: &str = include_str!("../../geo/shape/plane/xy.json");

fn list() -> Value {
    serde_json::from_str(LIST).unwrap()
}

fn index(fields: &Value) -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({ "properties": fields })).unwrap();
    engine.catalog().create(meta).unwrap();
    Items { dir, engine }
}

/// Whether the refusal of `answer` has `reason`, or one of its causes does.
fn is_refused(answer: &Value, reason: &str) -> bool {
    let mut error = &answer["error"];
    while !error.is_null() {
        if error["reason"].as_str().unwrap().ends_with(reason) {
            return true;
        }
        error = &error["caused_by"];
    }
    false
}

/// Refuses `others`, the cases with another answer than OpenSearch's.
fn none(others: &[String]) {
    assert!(others.is_empty(), "{}", others.join("\n"));
}

#[test]
fn definitions_are_read_as_listed() {
    let mut others = Vec::new();
    for case in list()["mappings"].as_array().unwrap() {
        let read = Mappings::parse(&json!({"properties": {"f": case["field"]}}));
        let is_alike = match &read {
            Ok(mappings) => mappings.render()["properties"]["f"] == case["answer"],
            Err(error) => is_refused(&case["answer"], &error.reason),
        };
        if !is_alike {
            others.push(format!("{case}\n  {read:?}"));
        }
    }
    none(&others);
}

#[test]
fn definitions_are_updated_as_listed() {
    let mut others = Vec::new();
    for case in list()["updates"].as_array().unwrap() {
        let mut mappings = Mappings::parse(&json!({"properties": {"f": case["from"]}})).unwrap();
        let to = MappingUpdate::parse(&json!({"properties": {"f": case["to"]}})).unwrap();
        let merged = mappings.merge(&to);
        let is_alike = match &merged {
            Ok(()) => mappings.render()["properties"]["f"] == case["answer"],
            Err(error) => is_refused(&case["answer"], &error.reason),
        };
        if !is_alike {
            others.push(format!("{case}\n  {merged:?}"));
        }
    }
    none(&others);
}

/// What `fields` shows of a document, with `_ignored`, as the list has it.
fn shown(items: &Items, field: &str) -> Value {
    let hit = |body: Value| items.search(&body).unwrap().hits.remove(0);
    let first = hit(json!({ "fields": [field] }));
    let text = hit(json!({"fields": [{"field": field, "format": "wkt"}]}));
    let mut shown = json!({"geojson": first["fields"][field], "wkt": text["fields"][field]});
    if !first["_ignored"].is_null() {
        shown["ignored"] = first["_ignored"].clone();
    }
    // OpenSearch cannot tell for the field with doc values.
    if field != "d" {
        let exists = json!({"query": {"exists": {"field": field}}});
        shown["exists"] = items.ids(&exists).len().into();
    }
    shown
}

#[test]
fn documents_are_read_as_listed() {
    let list = list();
    let items = index(&list["fields"]);
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({ "properties": list["fields"] })).unwrap();
    let mut others = Vec::new();
    for case in list["documents"].as_array().unwrap() {
        let field = case["field"].as_str().unwrap();
        let source = json!({ field: case["value"] });
        let found = match check(&Rules::of(&meta), "1", source.as_object().unwrap()) {
            Ok(()) => {
                items.put("1", &source);
                items.engine.refresh("items").unwrap();
                shown(&items, field)
            }
            Err(error) if is_refused(&case["answer"], &error.reason) => continue,
            Err(error) => error.reason.into(),
        };
        if found != case["answer"] {
            others.push(format!("{case}\n  {found}"));
        }
    }
    none(&others);
}

/// The points and shapes of the list, as OpenSearch scores them for a search.
#[test]
fn searches_find_what_is_listed() {
    let list = list();
    let items = index(&list["searched"]);
    for (kind, field) in [("points", "p"), ("shapes", "s")] {
        for (id, value) in list[kind].as_object().unwrap() {
            items.put(&format!("{field}-{id}"), &json!({ field: value }));
        }
    }
    items.engine.refresh("items").unwrap();
    let mut others = Vec::new();
    for case in list["searches"].as_array().unwrap() {
        let mut body = case["body"].clone();
        body.as_object_mut()
            .unwrap()
            .entry("size")
            .or_insert(50.into());
        let found = items.search(&body);
        let is_alike = match &found {
            Ok(found) => {
                let scores = found.hits.iter().map(|hit| {
                    let id = hit["_id"].as_str().unwrap().to_owned();
                    (id, hit["_score"].clone())
                });
                Value::Object(scores.collect::<Map<_, _>>()) == case["answer"]
            }
            Err(error) => is_refused(&case["answer"], &error.reason),
        };
        if !is_alike {
            let found = found.map(|found| found.hits).map_err(|error| error.reason);
            others.push(format!("{case}\n  {found:?}"));
        }
    }
    none(&others);
}
