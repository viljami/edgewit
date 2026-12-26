//! `xy_point` and `xy_shape` fields and the `xy_shape` query (ADR 0298), as OpenSearch 3.10.1 answers.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/xy/>
//! <https://docs.opensearch.org/3.10/query-dsl/geo-and-xy/xy/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    listed::{none, told},
};

/// Edgewit's own tests hold its fields against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/geo/shape/plane/xy.json");

fn list() -> Value {
    serde_json::from_str(LIST).unwrap()
}

/// What the list has of a refusal.
fn refusal(status: StatusCode, answer: &Value) -> Value {
    let error = &answer["error"];
    let mut refusal = json!({
        "status": status.as_u16(), "error": told(error), "root": told(&error["root_cause"][0]),
    });
    if let Some(shard) = error["failed_shards"].get(0) {
        refusal["shard"] = told(&shard["reason"]);
    }
    refusal
}

/// The definition of the field `f` of the index `name`, or why it was refused.
async fn defined((status, answer): (StatusCode, Value), name: &str) -> Value {
    if status != StatusCode::OK {
        return refusal(status, &answer);
    }
    let mut mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
    mapping[name]["mappings"]["properties"]["f"].take()
}

#[tokio::test]
async fn fields_are_defined_and_updated_as_listed() {
    let list = list();
    let name = unique_name("xy-fields");
    let path = format!("/{name}");
    let mut others = Vec::new();
    for case in list["mappings"].as_array().unwrap() {
        let body = json!({"mappings": {"properties": {"f": case["field"]}}}).to_string();
        let found = defined(call("PUT", &path, Some(&body)).await, &name).await;
        if found != case["answer"] {
            others.push(format!("{case}\n  {found}"));
        }
        delete_index_quietly(&name).await;
    }
    for case in list["updates"].as_array().unwrap() {
        let body = json!({"mappings": {"properties": {"f": case["from"]}}});
        put_index(&name, Some(&body)).await;
        let update = json!({"properties": {"f": case["to"]}}).to_string();
        let answer = call("PUT", &format!("{path}/_mapping"), Some(&update)).await;
        let found = defined(answer, &name).await;
        if found != case["answer"] {
            others.push(format!("{case}\n  {found}"));
        }
        delete_index_quietly(&name).await;
    }
    none(&others);
}

/// What a search shows of the one document of the index.
async fn shown(name: &str, field: &str) -> Value {
    let path = format!("/{name}/_search");
    let first = json!({ "fields": [field] }).to_string();
    let first = ok("POST", &path, Some(&first)).await["hits"]["hits"][0].take();
    let text = json!({"fields": [{"field": field, "format": "wkt"}]}).to_string();
    let text = ok("POST", &path, Some(&text)).await["hits"]["hits"][0].take();
    let mut shown = json!({"geojson": first["fields"][field], "wkt": text["fields"][field]});
    if !first["_ignored"].is_null() {
        shown["ignored"] = first["_ignored"].clone();
    }
    // OpenSearch fails on the field with doc values.
    if field != "d" {
        let exists = json!({"query": {"exists": {"field": field}}}).to_string();
        shown["exists"] = ok("POST", &path, Some(&exists)).await["hits"]["total"]["value"].take();
    }
    shown
}

#[tokio::test]
async fn documents_are_read_as_listed() {
    let list = list();
    let name = unique_name("xy-documents");
    let body = json!({"mappings": {"properties": list["fields"]}});
    put_index(&name, Some(&body)).await;
    let path = format!("/{name}/_doc/1?refresh=true");
    let mut others = Vec::new();
    for case in list["documents"].as_array().unwrap() {
        let field = case["field"].as_str().unwrap();
        let document = json!({ field: case["value"] }).to_string();
        let (status, answer) = call("PUT", &path, Some(&document)).await;
        let found = if status.is_success() {
            shown(&name, field).await
        } else {
            refusal(status, &answer)
        };
        if found != case["answer"] {
            others.push(format!("{case}\n  {found}"));
        }
    }
    delete_index_quietly(&name).await;
    none(&others);
}

#[tokio::test]
async fn searches_find_what_is_listed() {
    let list = list();
    let name = unique_name("xy-searches");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": list["searched"]},
    });
    put_index(&name, Some(&body)).await;
    for (kind, field) in [("points", "p"), ("shapes", "s")] {
        for (id, value) in list[kind].as_object().unwrap() {
            let document = json!({ field: value }).to_string();
            let path = format!("/{name}/_doc/{field}-{id}");
            let (status, _) = call("PUT", &path, Some(&document)).await;
            assert_eq!(status, StatusCode::CREATED, "{id}");
        }
    }
    ok("POST", &format!("/{name}/_refresh"), None).await;
    let path = format!("/{name}/_search?size=50");
    let mut others = Vec::new();
    for case in list["searches"].as_array().unwrap() {
        let (status, answer) = call("POST", &path, Some(&case["body"].to_string())).await;
        let found = if status == StatusCode::OK {
            let hits = answer["hits"]["hits"].as_array().unwrap().iter();
            let scores = hits.map(|hit| {
                let id = hit["_id"].as_str().unwrap().to_owned();
                (id, hit["_score"].clone())
            });
            Value::Object(scores.collect())
        } else {
            refusal(status, &answer)
        };
        if found != case["answer"] {
            others.push(format!("{case}\n  {found}"));
        }
    }
    let caps = ok("GET", &format!("/{name}/_field_caps?fields=p,s"), None).await;
    delete_index_quietly(&name).await;
    assert_eq!(caps["fields"], list["caps"]);
    none(&others);
}

/// A shape from another document, a filter of an alias, a saved query, fields inside `nested` objects and copies.
#[tokio::test]
async fn the_query_works_wherever_others_do() {
    let name = unique_name("xy-places");
    let point = json!({"type": "xy_point"});
    let body = json!({"mappings": {"properties": {
        "p": point, "copied": point, "s": {"type": "xy_shape"}, "q": {"type": "percolator"},
        "from": {"type": "keyword", "copy_to": "copied"},
        "n": {"type": "nested", "properties": {"p": point}},
    }}});
    put_index(&name, Some(&body)).await;
    let near = json!({"xy_shape": {"p": {"shape": "BBOX(0,500,500,0)"}}});
    let documents = [
        ("hall", json!({"s": "BBOX(0,500,500,0)"})),
        ("in", json!({"p": "200,300"})),
        ("out", json!({"p": "200,900"})),
        ("copy", json!({"from": "200,300"})),
        ("objects", json!({"n": [{"p": "900,900"}, {"p": [1, 2]}]})),
        ("saved", json!({ "q": near })),
    ];
    for (id, document) in documents {
        let path = format!("/{name}/_doc/{id}?refresh=true");
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let stored = |field: &str| {
        let shape = json!({"index": name, "id": "hall", "path": "s"});
        json!({"xy_shape": {field: {"indexed_shape": shape}}})
    };
    let alias = json!({ "filter": near }).to_string();
    ok("PUT", &format!("/{name}/_alias/{name}-near"), Some(&alias)).await;
    let every = json!({"match_all": {}});
    let cases = [
        (name.clone(), stored("p"), "in"),
        (format!("{name}-near"), every, "in"),
        (name.clone(), stored("copied"), "copy"),
        (
            name.clone(),
            json!({"nested": {"path": "n", "query": stored("n.p")}}),
            "objects",
        ),
        (
            name.clone(),
            json!({"percolate": {"field": "q", "document": {"p": "3,4"}}}),
            "saved",
        ),
    ];
    for (index, query, expected) in cases {
        let body = json!({ "query": query }).to_string();
        let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
        let hits = answer["hits"]["hits"].as_array().unwrap();
        let ids: Vec<_> = hits.iter().map(|hit| &hit["_id"]).collect();
        assert_eq!(ids, [expected], "{body}");
    }
    delete_index_quietly(&name).await;
}
