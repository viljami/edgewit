//! The field type `version`, as OpenSearch 3.10.1 has it (ADR 0390).
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/version/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, unique_name},
    mapped_source::answers,
};

/// The versions of the documents, in the order of their ids.
fn versions() -> Vec<Value> {
    vec![
        json!("1.0.0"),
        json!("1.0.0-alpha"),
        json!("1.0.0-alpha.1"),
        json!("1.0.0-Alpha.10"),
        json!("1.0.0-alpha.2"),
        json!("1.0.0-beta+build.5"),
        json!("1.0.0+b1"),
        json!("2.10.0"),
        json!("2.9.1"),
        json!("10.0.0"),
        json!(["3.0.0", "0.1.0", "3.0.0"]),
        Value::Null,
        json!([]),
        json!("[1.2.3]"),
        json!(" 1.2.4 "),
        json!("1 2 5"),
    ]
}

fn index() -> Value {
    let properties = json!({
        "a": {"type": "version", "copy_to": "c"},
        "c": {"type": "version"},
        "ni": {"type": "version", "index": false},
        "nd": {"type": "version", "doc_values": false},
        "nn": {"type": "version", "index": false, "doc_values": false},
        "s": {"type": "version", "store": true, "meta": {"unit": "x"}},
        "k": {"type": "keyword", "fields": {"v": {"type": "version"}}},
        "o": {"type": "nested", "properties": {"v": {"type": "version"}}},
    });
    json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": properties},
    })
}

fn documents() -> Value {
    let mut lines = Vec::new();
    for (id, version) in versions().into_iter().enumerate() {
        let mut document = json!({"o": [{"v": version}, {"v": "0.0.1"}]});
        for field in ["a", "ni", "nd", "nn", "s"] {
            document[field] = version.clone();
        }
        if id < 3 {
            document["k"] = version;
        }
        lines.push(format!("{{\"index\":{{\"_id\":\"{id}\"}}}}\n{document}\n"));
    }
    lines.concat().into()
}

/// What finds, sorts, groups and shows versions.
#[tokio::test]
async fn versions_are_found_and_ordered() {
    let id = unique_name("versions");
    let made = [
        ("PUT", "/ID", index()),
        ("POST", "/ID/_bulk?refresh=true", documents()),
    ];
    let done = answers(&id, &made).await;
    assert_eq!(done[1]["answer"]["errors"], false, "{done:?}");
    let searches: Vec<Value> = serde_json::from_str(include_str!("version_field.json")).unwrap();
    let mut requests = Vec::new();
    for mut body in searches {
        body["_source"] = false.into();
        if body["size"].is_null() {
            body["size"] = 30.into();
        }
        requests.push(("POST", "/ID/_search", body));
    }
    let mut found = answers(&id, &requests).await;
    for (answer, (.., body)) in found.iter_mut().zip(requests) {
        answer["request"] = body;
    }
    delete_index_quietly(&id).await;
    assert_json_snapshot!(found);
}

/// The parameters of the type, the texts that are no version, and what else an index says about the field.
#[tokio::test]
async fn versions_are_mapped_and_read() {
    let id = unique_name("versions");
    let mut plain = index();
    // OpenSearch's explanations tell the documents apart from their nested objects; Edgewit's do not.
    plain["mappings"]["properties"]["o"]["type"] = "object".into();
    let mut requests = vec![("PUT", "/ID", plain), ("GET", "/ID/_mapping", Value::Null)];
    for (name, value) in [
        ("null_value", json!("1.0.0")),
        ("ignore_above", json!(3)),
        ("normalizer", json!("lowercase")),
        ("ignore_malformed", json!(true)),
        ("norms", json!(true)),
        ("boost", json!(2)),
        ("similarity", json!("boolean")),
        ("index", json!("x")),
        ("doc_values", Value::Null),
        ("doc_values", json!(true)),
        ("store", json!("false")),
        ("fields", json!({"t": {"type": "text"}})),
    ] {
        let mut field = json!({"type": "version"});
        field[name] = value;
        requests.push((
            "PUT",
            "/ID/_mapping",
            json!({"properties": {"p": {"properties": {name: field}}}}),
        ));
    }
    for field in [
        json!({"type": "version", "index": false}),
        json!({"type": "version", "store": true}),
        json!({"type": "keyword"}),
    ] {
        requests.push(("PUT", "/ID/_mapping", json!({"properties": {"a": field}})));
    }
    requests.push(("GET", "/ID/_mapping", Value::Null));
    requests.push(("GET", "/ID/_mapping/field/s?include_defaults", Value::Null));
    for version in [
        json!("1.0"),
        json!("v1.0.0"),
        json!(""),
        json!("1.0.0-01"),
        json!("99999999999.0.0"),
        json!(1.5),
        json!(true),
        json!("a b"),
        json!(["1.0.0", "x"]),
    ] {
        requests.push(("PUT", "/ID/_doc/1", json!({"a": version})));
    }
    requests.push(("PUT", "/ID/_doc/1", json!({"a": "1.0.0", "s": " 1 2 3 "})));
    requests.push((
        "GET",
        "/ID/_doc/1?realtime=false&refresh=true&stored_fields=s",
        Value::Null,
    ));
    requests.push(("GET", "/ID/_field_caps?fields=a,ni,nd,nn", Value::Null));
    requests.push(("GET", "/ID/_termvectors/1?fields=a", Value::Null));
    requests.push((
        "POST",
        "/ID/_analyze",
        json!({"field": "a", "text": "1.0.0"}),
    ));
    for query in [
        json!({"term": {"a": "1.0.0"}}),
        json!({"term": {"nd": "1.0.0"}}),
        json!({"term": {"ni": "1.0.0"}}),
        json!({"terms": {"a": ["2.0.0", "1.0.0"]}}),
        json!({"range": {"a": {"gt": "1.0.0", "lte": "2.0.0-Rc"}}}),
        json!({"range": {"nd": {"gte": "1.0.0"}}}),
        json!({"range": {"ni": {"lt": "1.0.0"}}}),
        json!({"range": {"a": {}}}),
    ] {
        requests.push((
            "POST",
            "/ID/_validate/query?explain=true",
            json!({ "query": query }),
        ));
    }
    let mut found = answers(&id, &requests).await;
    for (answer, (.., body)) in found.iter_mut().zip(requests) {
        answer["body"] = body;
    }
    delete_index_quietly(&id).await;
    assert_json_snapshot!(found);
}
