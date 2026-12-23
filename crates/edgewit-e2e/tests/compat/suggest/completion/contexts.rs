//! Texts to complete in a category or a place.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/autocomplete/#context-suggester>

use std::collections::BTreeSet;

use reqwest::StatusCode;
use serde_json::{Map, Value, json};

use super::{add, index};
use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// The status, type, reason and first cause's reason of an error.
fn error(status: StatusCode, answer: &Value) -> Value {
    let error = &answer["error"];
    let cause = &error["failed_shards"][0]["reason"];
    let cause = if cause.is_null() {
        &error["caused_by"]
    } else {
        cause
    };
    json!([
        status.as_u16(),
        error["type"],
        error["reason"],
        cause["reason"]
    ])
}

/// The mapping that a field with `contexts` gets, or the error.
async fn mapped(contexts: &Value) -> Value {
    let index = unique_name("contexts");
    let body = json!({"mappings": {"properties": {
        "s": {"type": "completion", "contexts": contexts},
        "place": {"type": "geo_point"}, "word": {"type": "keyword"},
    }}});
    let created = put_index(&index, Some(&body)).await;
    let status = created.status();
    if status != StatusCode::OK {
        let answer: Value = created.json().await.unwrap();
        return json!([
            status.as_u16(),
            answer["error"]["type"],
            answer["error"]["reason"]
        ]);
    }
    let (_, answer) = call("GET", &format!("/{index}/_mapping"), None).await;
    delete_index_quietly(&index).await;
    answer[&index]["mappings"]["properties"]["s"]["contexts"].clone()
}

#[tokio::test]
async fn contexts_of_the_mapping() {
    let geo = |precision: Value| json!([{"name": "g", "type": "geo", "precision": precision}]);
    let mut all = Map::new();
    for (name, contexts) in [
        (
            "a list",
            json!([{"name": "c", "type": "category"}, {"name": "g", "type": "GEO"}]),
        ),
        (
            "one",
            json!({"name": "c", "type": "Category", "path": "nowhere"}),
        ),
        (
            "a path",
            json!([{"name": "g", "type": "geo", "path": "place"}]),
        ),
        ("an empty list", json!([])),
        ("null", json!(null)),
        ("text", json!("c")),
        ("no name", json!([{"type": "geo"}])),
        ("no type", json!([{"name": "g"}])),
        ("another type", json!([{"name": "g", "type": "x"}])),
        (
            "another parameter",
            json!([{"name": "c", "type": "category", "precision": 1}]),
        ),
        (
            "a path of no field",
            json!([{"name": "g", "type": "geo", "path": "nowhere"}]),
        ),
        (
            "a path of words",
            json!([{"name": "g", "type": "geo", "path": "word"}]),
        ),
        ("letters", geo(json!(12))),
        ("a distance", geo(json!("5km"))),
        ("a number as text", geo(json!("5"))),
        ("a fraction", geo(json!(100.5))),
        ("no distance", geo(json!("x"))),
    ] {
        all.insert(name.to_owned(), mapped(&contexts).await);
    }
    insta::assert_json_snapshot!(all);
}

/// An index whose completion fields have contexts of their own (`s`) or of other fields.
async fn with_contexts(docs: &[Value]) -> String {
    let of = |contexts: Value| json!({"type": "completion", "contexts": contexts});
    let properties = json!({
        "s": of(json!([{"name": "c", "type": "category"}, {"name": "g", "type": "geo"}])),
        "of_word": of(json!([{"name": "c", "type": "category", "path": "word"}])),
        "of_text": of(json!([{"name": "c", "type": "category", "path": "text"}])),
        "of_number": of(json!([{"name": "c", "type": "category", "path": "number"}])),
        "of_place": of(json!([{"name": "g", "type": "geo", "path": "place", "precision": 4}])),
        "plain": {"type": "completion"},
        "word": {"type": "keyword", "ignore_above": 5}, "text": {"type": "text"},
        "number": {"type": "long"}, "place": {"type": "geo_point"},
    });
    index(1, properties, docs).await
}

#[tokio::test]
async fn contexts_of_a_document() {
    let index = with_contexts(&[]).await;
    let own = |contexts: Value| json!({"s": {"input": "na", "contexts": contexts}});
    let mut all = Map::new();
    for (name, doc) in [
        ("none", json!({"s": "na"})),
        ("an empty object", own(json!({}))),
        ("an empty list of one", own(json!({"c": []}))),
        ("null", own(json!(null))),
        ("a list", own(json!([{"c": "a"}]))),
        ("a category", own(json!({"c": "a"}))),
        ("categories", own(json!({"c": ["a", 1, true, 1.5]}))),
        ("a null category", own(json!({"c": null}))),
        ("an object as a category", own(json!({"c": [{"a": 1}]}))),
        ("another name", own(json!({"x": "a"}))),
        ("a reserved character", own(json!({"c": "a\u{1d}b"}))),
        ("a geohash", own(json!({"g": "u4pruydqqvj"}))),
        ("letters that are no geohash", own(json!({"g": "!!"}))),
        ("a point", own(json!({"g": {"lat": 1, "lon": 2}}))),
        ("a pair", own(json!({"g": [1.0, 2.0]}))),
        ("pairs", own(json!({"g": [[1.0, 2.0], [3, 4]]}))),
        ("a pair of one", own(json!({"g": [1.0]}))),
        ("a pair of three", own(json!({"g": [1, 2, 3]}))),
        ("half a point", own(json!({"g": {"lat": 1}}))),
        ("a number as a place", own(json!({"g": 5}))),
        (
            "a field without contexts",
            json!({"plain": {"input": "na", "contexts": {"c": "a"}}}),
        ),
        ("a word", json!({"of_word": "na", "word": "a"})),
        ("no word", json!({"of_word": "na"})),
        (
            "a word that is too long",
            json!({"of_word": "na", "word": "abcdef"}),
        ),
        ("a text", json!({"of_text": "na", "text": "Big cat"})),
        ("a number", json!({"of_number": "na", "number": 1})),
        ("a place", json!({"of_place": "na", "place": "1,2"})),
        ("no place", json!({"of_place": "na"})),
        ("nothing to complete", json!({"s": null})),
        ("a blank text", json!({"s": " "})),
    ] {
        let (status, answer) = add(&index, "1", &doc).await;
        let shown = if status.is_success() {
            json!("ok")
        } else {
            error(status, &answer)
        };
        all.insert(name.to_owned(), shown);
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(all);
}

/// What `suggestion` gives on `index`: the text, document, score and contexts of each option.
async fn found(index: &str, suggestion: &Value) -> Value {
    let body = json!({"suggest": {"s": suggestion}}).to_string();
    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
    let Some(options) = answer["suggest"]["s"][0]["options"].as_array() else {
        return error(status, &answer);
    };
    let options = options.iter().map(|option| {
        let contexts = option["contexts"].as_object().unwrap().iter();
        let contexts = contexts.map(|(name, values)| {
            // In no order.
            let values = values.as_array().unwrap().iter().filter_map(Value::as_str);
            let values: BTreeSet<&str> = values.collect();
            (name.clone(), json!(values).to_string().replace('"', ""))
        });
        let contexts: Map<String, Value> = contexts
            .map(|(name, values)| (name, values.into()))
            .collect();
        json!([option["text"], option["_id"], option["_score"], contexts])
    });
    options.collect()
}

fn documents() -> Vec<Value> {
    let own = |text: &str, weight: u32, contexts: Value| json!({"s": {"input": text, "weight": weight, "contexts": contexts}});
    vec![
        own("nab one", 3, json!({"c": ["a", "ab"]})),
        own("nab two", 5, json!({"c": "b"})),
        own("nad three", 0, json!({"c": ["a", "b"], "g": "u4pruy"})),
        own("other", 7, json!({"g": "u4pruz"})),
        own("nab five", 2, json!({"g": ["u4prux", "ezs42e"]})),
        own("the nab", 4, json!({"c": "a"})),
        own("nab six", 1, json!({"c": ""})),
        json!({"of_word": "nab", "word": ["x", "y"]}),
        json!({"of_place": "nab", "place": {"lat": 57.64, "lon": 10.4}}),
    ]
}

#[tokio::test]
async fn texts_of_a_category() {
    let index = with_contexts(&documents()).await;
    let mut all = Map::new();
    for (name, wanted) in [
        ("one", json!({"c": "a"})),
        ("two", json!({"c": ["a", "b"]})),
        (
            "boosts",
            json!({"c": [{"context": "a", "boost": 2}, {"context": "b", "boost": 5}]}),
        ),
        ("a start", json!({"c": {"context": "a", "prefix": true}})),
        (
            "a start and more",
            json!({"c": [{"context": "a", "prefix": true, "boost": 3}, {"context": "ab", "boost": 7}]}),
        ),
        (
            "one twice",
            json!({"c": [{"context": "a", "boost": 3}, {"context": "a", "boost": 7}]}),
        ),
        ("the empty one", json!({"c": ""})),
        ("a number", json!({"c": 5})),
        ("none", json!({})),
        ("an empty list", json!({"c": []})),
        ("null", json!({"c": null})),
        ("a boost of 0", json!({"c": {"context": "a", "boost": 0}})),
        ("another option", json!({"c": {"context": "a", "x": 1}})),
        ("another name", json!({"x": "a"})),
        ("a reserved character", json!({"c": "a\u{1d}"})),
        ("a list of objects", json!([{"c": "a"}])),
        ("two names", json!({"c": "a", "g": "u4pruy"})),
    ] {
        let completion = json!({"field": "s", "contexts": wanted});
        let suggestion = json!({"prefix": "na", "completion": completion});
        all.insert(name.to_owned(), found(&index, &suggestion).await);
    }
    for (name, suggestion) in [
        (
            "no contexts",
            json!({"prefix": "na", "completion": {"field": "s"}}),
        ),
        (
            "contexts of a plain field",
            json!({"prefix": "na", "completion": {"field": "plain", "contexts": {"c": "a"}}}),
        ),
        (
            "the old name",
            json!({"prefix": "na", "completion": {"field": "s", "context": {"c": "a"}}}),
        ),
        (
            "a regular expression",
            json!({"regex": "n.b", "completion": {"field": "s", "contexts": {"c": "a"}}}),
        ),
        (
            "a separator in it",
            json!({"regex": ".na", "completion": {"field": "s", "contexts": {"c": "a"}}}),
        ),
        (
            "a misspelled text",
            json!({"prefix": "nob", "completion": {"field": "s", "fuzzy": {}, "contexts": {"c": [{"context": "a", "boost": 3}]}}}),
        ),
        (
            "each text once",
            json!({"prefix": "nad", "completion": {"field": "s", "skip_duplicates": true, "contexts": {"c": ["a", "b"]}}}),
        ),
        (
            "of a word",
            json!({"prefix": "na", "completion": {"field": "of_word", "contexts": {"c": ["x", "y"]}}}),
        ),
        (
            "of a place",
            json!({"prefix": "na", "completion": {"field": "of_place", "contexts": {"g": "u4pr"}}}),
        ),
    ] {
        all.insert(name.to_owned(), found(&index, &suggestion).await);
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(all);
}

#[tokio::test]
async fn texts_of_a_place() {
    let index = with_contexts(&documents()).await;
    let here = json!({"geohash": "u4pruy"});
    let mut all = Map::new();
    for (name, wanted) in [
        ("a cell and those around it", json!("u4pruy")),
        ("a point", json!({"lat": 57.64, "lon": 10.4})),
        (
            "a point as the context",
            json!({"context": {"lat": 57.64, "lon": 10.4}}),
        ),
        (
            "GeoJSON",
            json!({"context": {"type": "Point", "coordinates": [10.4, 57.64]}}),
        ),
        ("fewer letters", json!({"context": here, "precision": 3})),
        ("a distance", json!({"context": here, "precision": "5km"})),
        (
            "cells around larger ones",
            json!({"context": here, "neighbours": [1, "100km"], "boost": 3}),
        ),
        (
            "cells around smaller ones",
            json!({"context": here, "neighbours": [6, 12]}),
        ),
        (
            "two places",
            json!([{"context": here, "boost": 4}, {"context": {"geohash": "ezs42e"}, "boost": 9}]),
        ),
        ("no geohash", json!("!!")),
        ("an empty geohash", json!("")),
        ("a number", json!(5)),
        ("text as the context", json!({"context": "u4pruy"})),
        ("an empty context", json!({"context": {}})),
        (
            "too many letters",
            json!({"context": here, "precision": 13}),
        ),
        (
            "too short a distance",
            json!({"context": here, "precision": "1cm"}),
        ),
        (
            "letters that are no distance",
            json!({"context": here, "precision": "x"}),
        ),
        (
            "no letters around",
            json!({"context": here, "neighbours": [0]}),
        ),
        ("a boost of 0", json!({"context": here, "boost": 0})),
        ("another option", json!({"x": 1})),
        ("a latitude of letters", json!({"lat": "x", "lon": 1})),
    ] {
        let completion = json!({"field": "s", "contexts": {"g": wanted}});
        let suggestion = json!({"prefix": "na", "completion": completion});
        all.insert(name.to_owned(), found(&index, &suggestion).await);
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(all);
}
