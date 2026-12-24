//! What documents have in fields with `null_value`, `copy_to`, `coerce` and `meta`, as OpenSearch 3.10.1 answers (ADR 0203).
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/index/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

/// The answers to writing each of `documents`, the mapping after them, and what `columns` have and which documents have a
/// value there. `fields` shows what `_source` has.
pub(crate) async fn written(mappings: Value, documents: &[Value], columns: &[&str]) -> Value {
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": mappings});
    let mut t = Transcript::create("field-parameters-documents", &body).await;
    let mut refused = Vec::new();
    for (id, document) in documents.iter().enumerate() {
        let path = format!("/{{index}}/_doc/{id}?refresh=true");
        let answer = t.send("PUT", &path, Some(&document.to_string())).await;
        if let Some(error) = answer.get("error") {
            refused.push(json!({"document": document, "error": error}));
        }
    }
    let mapping = t.send("GET", "/{index}/_mapping", None).await;
    let search = json!({"docvalue_fields": columns, "size": 100});
    let found = t
        .send("POST", "/{index}/_search", Some(&search.to_string()))
        .await;
    let mut hits = found["hits"]["hits"].as_array().unwrap().clone();
    hits.sort_by_key(|hit| hit["_id"].as_str().unwrap().parse::<usize>().unwrap());
    let hits: Vec<Value> = hits
        .iter()
        .map(|hit| json!({"source": hit["_source"], "columns": hit["fields"], "ignored": hit["_ignored"]}))
        .collect();
    t.finish().await;
    json!({"refused": refused, "mapping": mapping["{index}"], "hits": hits})
}

#[tokio::test]
async fn a_null_has_the_null_value() {
    let properties = json!({
        "l": {"type": "long", "null_value": 7},
        "s": {"type": "scaled_float", "scaling_factor": 10, "null_value": 1.26},
        "d": {"type": "date", "null_value": "2020-01-01"},
        "n": {"type": "date_nanos", "null_value": "2020-01-01"},
        "b": {"type": "boolean", "null_value": true},
        "i": {"type": "ip", "null_value": "10.0.0.1"},
        "g": {"type": "geo_point", "null_value": "1,2"},
        "k": {"type": "keyword", "null_value": "NULL"},
        "short": {"type": "keyword", "null_value": "NULL", "ignore_above": 3},
        "w": {"type": "wildcard", "null_value": "NULL"},
        "t": {"type": "text", "fields": {"raw": {"type": "keyword", "null_value": "NULL"}}},
    });
    let documents = [
        json!({"l": null, "s": null, "d": null, "n": null, "b": null, "i": null, "g": null, "k": null, "short": null, "w": null, "t": null}),
        json!({"l": [1, null], "s": [null], "d": [null, "2021-01-01"], "k": ["a", null, "b", null], "t": ["a", null]}),
        json!({"l": "", "s": ""}),
        json!({"l": [], "k": []}),
        json!({"other": 1}),
    ];
    let columns = [
        "l", "s", "d", "n", "b", "i", "g", "k", "short", "w", "t.raw",
    ];
    assert_json_snapshot!(written(json!({ "properties": properties }), &documents, &columns).await);
}

#[tokio::test]
async fn copies() {
    let properties = json!({
        "a": {"type": "keyword", "copy_to": ["b", "all"]},
        "b": {"type": "keyword", "copy_to": "c", "null_value": "NULL"},
        "c": {"type": "keyword"},
        "n": {"type": "long", "copy_to": ["all", "x", "double"]},
        "null": {"type": "keyword", "null_value": "own", "copy_to": "b"},
        "double": {"type": "double"},
        "point": {"type": "geo_point", "copy_to": "points"},
        "points": {"type": "geo_point"},
        "all": {"type": "keyword"},
        "o": {"properties": {"p": {"type": "keyword", "copy_to": ["o.q", "all"]}, "q": {"type": "keyword"}}},
        "to_alias": {"type": "keyword", "copy_to": "alias"},
        "alias": {"type": "alias", "path": "c"},
    });
    let documents = [
        json!({"a": "fox"}),
        json!({"a": ["x", "y"], "n": [1, 2], "all": "own"}),
        json!({"b": "only to c"}),
        json!({"a": null, "null": null}),
        json!({"o": [{"p": "1"}, {"p": "2", "q": "3"}]}),
        json!({"o.p": "dotted"}),
        json!({"point": [1, 2]}),
        json!({"point": ["1,2", "3,4"], "points": [5, 6]}),
        json!({"to_alias": "refused"}),
    ];
    let columns = ["a", "b", "c", "x", "double", "points", "all", "o.q"];
    assert_json_snapshot!(written(json!({ "properties": properties }), &documents, &columns).await);
}

/// A copy adds a field as any value does.
#[tokio::test]
async fn copies_to_new_fields() {
    let properties = json!({
        "t": {"type": "text", "copy_to": "word"},
        "l": {"type": "long", "copy_to": "deep.er.number"},
    });
    let documents = [json!({"t": "fox", "l": "7"}), json!({"t": "2020-01-01"})];
    let mut shown = Vec::new();
    for dynamic in ["true", "false", "strict"] {
        let mappings = json!({"dynamic": dynamic, "properties": properties});
        shown.push(written(mappings, &documents, &[]).await);
    }
    assert_json_snapshot!(shown);
}

/// The value of a copy must fit its field, unless that skips it.
#[tokio::test]
async fn copies_that_do_not_fit() {
    let properties = json!({
        "a": {"type": "keyword", "copy_to": "number"},
        "b": {"type": "keyword", "copy_to": "lenient"},
        "number": {"type": "long"},
        "lenient": {"type": "long", "ignore_malformed": true},
    });
    let documents = [
        json!({"a": "fox"}),
        json!({"a": "7"}),
        json!({"b": ["fox", "8"]}),
    ];
    let columns = ["number", "lenient"];
    assert_json_snapshot!(written(json!({ "properties": properties }), &documents, &columns).await);
}

/// A copy inside a `nested` object stays with its object, and one to the document has those of all.
#[tokio::test]
async fn copies_in_nested_objects() {
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "n": {"type": "nested", "properties": {
            "a": {"type": "keyword", "copy_to": ["n.both", "all"]},
            "b": {"type": "keyword", "copy_to": "n.both", "null_value": "none"},
            "both": {"type": "keyword"},
        }},
        "all": {"type": "keyword"},
    }}});
    let mut t = Transcript::create("copies-nested", &body).await;
    let document = json!({"n": [{"a": "x", "b": "1"}, {"a": "y", "b": null, "both": "own"}]});
    t.setup("PUT", "/{index}/_doc/1?refresh=true", &document.to_string())
        .await;
    for words in [
        ["x", "1"],
        ["y", "own"],
        ["x", "own"],
        ["x", "y"],
        ["none", "y"],
    ] {
        let both: Vec<Value> = words
            .iter()
            .map(|word| json!({"term": {"n.both": word}}))
            .collect();
        let query = json!({"query": {"nested": {"path": "n", "query": {"bool": {"must": both}}}}});
        t.send("POST", "/{index}/_count", Some(&query.to_string()))
            .await;
    }
    for word in ["x", "y", "own"] {
        let query = json!({"query": {"term": {"all": word}}});
        t.send("POST", "/{index}/_count", Some(&query.to_string()))
            .await;
    }
    let query = json!({"query": {"nested": {"path": "n", "query": {"term": {"n.b": "none"}}}}});
    t.send("POST", "/{index}/_count", Some(&query.to_string()))
        .await;
    assert_json_snapshot!(t.finish().await);
}

/// Searches of a field that others are copied to: a phrase, a list of buckets and the best document.
#[tokio::test]
async fn searches_of_copies() {
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "first": {"type": "text", "copy_to": "name"},
        "last": {"type": "text", "copy_to": ["name", "names"]},
        "name": {"type": "text"},
        "names": {"type": "keyword"},
    }}});
    let mut t = Transcript::create("copies-searches", &body).await;
    let lines = [
        json!({"index": {"_id": "1"}}),
        json!({"first": "John", "last": "Smith"}),
        json!({"index": {"_id": "2"}}),
        json!({"first": "Anna Maria", "last": "John"}),
    ]
    .map(|line| format!("{line}\n"));
    t.setup("POST", "/{index}/_bulk?refresh=true", &lines.concat())
        .await;
    for search in [
        json!({"_source": false, "query": {"match": {"name": {"query": "john smith", "operator": "and"}}}}),
        json!({"_source": false, "query": {"match_phrase": {"name": "anna maria"}}}),
        json!({"_source": false, "query": {"match": {"name": "john"}}}),
        json!({"size": 0, "aggs": {"names": {"terms": {"field": "names"}}}}),
        json!({"_source": ["name"], "query": {"term": {"names": "Smith"}}, "fields": ["name", "last"]}),
        json!({"_source": false, "query": {"match": {"name": "smith"}}, "highlight": {"fields": {"name": {}}}}),
    ] {
        t.send(
            "POST",
            "/{index}/_search?filter_path=-took",
            Some(&search.to_string()),
        )
        .await;
    }
    t.send("GET", "/{index}/_doc/1", None).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn numbers_that_are_not_coerced() {
    let mut properties =
        json!({"skips": {"type": "integer", "coerce": false, "ignore_malformed": true}});
    let mut columns = vec!["skips"];
    let mut documents: Vec<Value> = [json!("5"), json!(1.5), json!([1, "5", 2]), json!("")]
        .iter()
        .map(|value| json!({"skips": value}))
        .collect();
    for kind in [
        "long",
        "integer",
        "short",
        "byte",
        "unsigned_long",
        "double",
        "float",
        "half_float",
        "scaled_float",
    ] {
        properties[kind] = json!({"type": kind, "coerce": false});
        columns.push(kind);
        for value in [
            json!(1),
            json!(1.0),
            json!(1.5),
            json!("1"),
            json!(""),
            json!(null),
        ] {
            documents.push(json!({ kind: value }));
        }
    }
    properties["scaled_float"]["scaling_factor"] = 10.into();
    assert_json_snapshot!(written(json!({ "properties": properties }), &documents, &columns).await);
}

/// `index.mapping.coerce` is for the number fields that do not say it themselves.
#[tokio::test]
async fn numbers_in_an_index_that_does_not_coerce() {
    let mut t = Transcript::create(
        "index-coerce",
        &json!({
            "settings": {"index.mapping.coerce": false},
            "mappings": {"properties": {
                "whole": {"type": "integer"},
                "scaled": {"type": "scaled_float", "scaling_factor": 10},
                "coerced": {"type": "integer", "coerce": true},
                "skipped": {"type": "integer", "ignore_malformed": true},
                "text": {"type": "text", "fields": {"n": {"type": "long", "ignore_malformed": true}}},
                "area": {"type": "geo_shape"},
            }},
        }),
    )
    .await;
    t.send("GET", "/{index}/_settings?filter_path=*.*.*.mapping", None)
        .await;
    t.send("GET", "/{index}/_mapping", None).await;
    let open = json!({"type": "Polygon", "coordinates": [[[0, 0], [0, 1], [1, 1]]]});
    for document in [
        json!({"whole": "5"}),
        json!({"whole": 1.5}),
        json!({"whole": 1.0}),
        json!({"scaled": "1.5"}),
        json!({"coerced": "5"}),
        json!({"coerced": 1.5}),
        json!({"skipped": "5"}),
        json!({"text": "5"}),
        json!({"area": open}),
        json!({"new": 5}),
        json!({"new": "5"}),
    ] {
        t.send("PUT", "/{index}/_doc/1", Some(&document.to_string()))
            .await;
    }
    let setting = |value: Value| json!({"index.mapping.coerce": value}).to_string();
    t.send("PUT", "/{index}/_settings", Some(&setting(json!("x"))))
        .await;
    t.setup("POST", "/{index}/_close", "").await;
    t.send("PUT", "/{index}/_settings", Some(&setting(json!(true))))
        .await;
    t.setup("POST", "/{index}/_open?wait_for_active_shards=1", "")
        .await;
    t.send(
        "PUT",
        "/{index}/_doc/2?filter_path=result",
        Some(r#"{"whole": "5"}"#),
    )
    .await;
    assert_json_snapshot!(t.finish().await);
}

/// `_field_caps` lists the texts of every index.
#[tokio::test]
async fn meta_in_field_caps() {
    let mut t = Transcript::create(
        "field-meta",
        &json!({"mappings": {"properties": {
            "f": {"type": "long", "meta": {"unit": "ms", "kind": "gauge"}},
            "g": {"type": "long"},
        }}}),
    )
    .await;
    let other = json!({"mappings": {"properties": {
        "f": {"type": "long", "meta": {"unit": "s"}},
        "g": {"type": "keyword", "meta": {"unit": "s"}},
    }}});
    t.setup("PUT", "/{index}-2", &other.to_string()).await;
    t.send("GET", "/{index}/_field_caps?fields=f,g", None).await;
    t.send("GET", "/{index},{index}-2/_field_caps?fields=f,g", None)
        .await;
    t.setup("DELETE", "/{index}-2", "").await;
    assert_json_snapshot!(t.finish().await);
}
