//! `ignore_malformed`, on a field and as `index.mapping.ignore_malformed`, and the metadata field `_ignored`, as OpenSearch
//! 3.10.1 answers them (ADR 0162).
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/ignore-malformed/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{call::call, index::unique_name, transcript::Transcript};

/// Fields of every type, each with values that fit it and values that do not.
const FIELDS: [(&str, &str); 17] = [
    (
        "long",
        "[1, 1.5, \"7\", \"\", \"x\", true, 1e40, {\"a\": 1}, {}, [], [\"1\", \"x\", 3], [[1, \"x\"]], [{\"a\": 1}, 2], null, \" \"]",
    ),
    (
        "integer",
        "[1, 3000000000, \"x\", {\"a\": 1}, [3000000000, 4]]",
    ),
    ("short", "[1, 40000, \"x\"]"),
    ("byte", "[1, 200, \"x\"]"),
    (
        "double",
        "[1.5, \"x\", \"\", \"NaN\", false, {\"a\": 1}, [\"x\", 2.5]]",
    ),
    (
        "float",
        "[1.5, \"x\", \"\", 1e40, {\"a\": 1}, [\"x\", 2.5]]",
    ),
    (
        "half_float",
        "[1.1, \"x\", \"\", 65519, 65520, {\"a\": 1}, [\"x\", 2.5]]",
    ),
    (
        "scaled_float",
        "[1.234, \"x\", \"\", \"NaN\", {\"a\": 1}, [\"x\", 2.5]]",
    ),
    (
        "unsigned_long",
        "[1.9, 18446744073709551615, -1, -0.5, \"-1\", \"x\", \"\", {\"a\": 1}, [\"x\", 4]]",
    ),
    (
        "date",
        "[0, \"2020-01-02\", \"x\", \"\", true, {\"a\": 1}, [\"x\", 5]]",
    ),
    (
        "ip",
        "[\"10.0.0.1\", \"x\", \"\", 5, {\"a\": 1}, [\"x\", \"::1\"]]",
    ),
    ("boolean", "[true, \"x\", 1, {\"a\": 1}, [\"x\", false]]"),
    ("keyword", "[\"a\", 1, {\"a\": 1}, [{\"a\": 1}, \"b\"]]"),
    ("text", "[\"a\", 1, {\"a\": 1}, [{\"a\": 1}, \"b\"]]"),
    ("object", "[{\"a\": 1}, \"x\"]"),
    ("nested", "[{\"a\": 1}, \"x\"]"),
    (
        "geo_point",
        "[[1, 2], \"x!\", \"\", true, {\"lat\": \"x\", \"lon\": 1}, {\"lat\": 1}, [[1, 2], \"x!\"], [[1, 2], [3, 4]], {\"lat\": 100, \"lon\": 3}, {\"lat\": -100, \"lon\": 3}, {\"lat\": 10, \"lon\": 181}, {\"lat\": 10, \"lon\": -540}, {\"lat\": 270, \"lon\": 0}, {\"lat\": -90, \"lon\": 540}, {\"lat\": 90, \"lon\": -180}, [200, 95], \"95,200\", \"POINT (200 95)\"]",
    ),
];

/// The types that take the parameter.
fn takes_the_parameter(kind: &str) -> bool {
    !["boolean", "keyword", "text", "object", "nested"].contains(&kind)
}

/// Writes each value of [`FIELDS`] in a document of its own, and shows for each the error, or what the document has in
/// `_ignored` and which values it is found by.
async fn values(setting: Option<bool>, parameter: Option<bool>) -> Value {
    let mut properties = Map::new();
    for (kind, _) in FIELDS {
        let mut field = json!({"type": kind});
        if kind == "scaled_float" {
            field["scaling_factor"] = 100.into();
        }
        if takes_the_parameter(kind)
            && let Some(flag) = parameter
        {
            field["ignore_malformed"] = flag.into();
        }
        properties.insert(format!("f_{kind}"), field);
    }
    let mut body = json!({
        "settings": {"number_of_shards": 1},
        "mappings": {"properties": properties},
    });
    if let Some(flag) = setting {
        body["settings"]["index.mapping.ignore_malformed"] = flag.into();
    }
    let mut t = Transcript::create("ignore-malformed-values", &body).await;
    let mut lines = String::new();
    let mut shown = Vec::new();
    for (kind, values) in FIELDS {
        let values: Vec<Value> = serde_json::from_str(values).unwrap();
        for value in values {
            let id = shown.len();
            lines.push_str(&json!({"index": {"_id": id.to_string()}}).to_string());
            lines.push('\n');
            lines.push_str(&json!({format!("f_{kind}"): value}).to_string());
            lines.push('\n');
            shown.push(json!({"field": kind, "value": value}));
        }
    }
    let written = t
        .send("POST", "/{index}/_bulk?refresh=true", Some(&lines))
        .await;
    for (entry, item) in shown.iter_mut().zip(written["items"].as_array().unwrap()) {
        if let Some(reason) = item["index"]["error"]["reason"].as_str() {
            // Java writes the number its own way.
            entry["error"] = reason.replace("1.0E40", "1e+40").into();
        }
    }
    let columns: Vec<String> = FIELDS
        .into_iter()
        .filter(|(kind, _)| !["text", "object", "nested", "geo_point"].contains(kind))
        .map(|(kind, _)| format!("f_{kind}"))
        .collect();
    let search = json!({
        "size": 500, "_source": false, "docvalue_fields": columns, "fields": ["f_geo_point"],
        "query": {"bool": {"must": {"match_all": {}}, "should": {"exists": {"field": "f_text"}}}},
    });
    let found = t
        .send("POST", "/{index}/_search", Some(&search.to_string()))
        .await;
    for hit in found["hits"]["hits"].as_array().unwrap() {
        let id: usize = hit["_id"].as_str().unwrap().parse().unwrap();
        shown[id]["_ignored"] = hit["_ignored"].clone();
        let mut kept = hit["fields"].clone();
        if hit["_score"] == 2.0 {
            kept = "text".into();
        }
        shown[id]["found_by"] = kept;
    }
    t.finish().await;
    shown.into()
}

#[tokio::test]
async fn values_that_fit_and_do_not() {
    assert_json_snapshot!(values(None, None).await);
}

#[tokio::test]
async fn a_field_skips_what_does_not_fit() {
    assert_json_snapshot!(values(None, Some(true)).await);
}

#[tokio::test]
async fn every_field_skips_what_does_not_fit() {
    assert_json_snapshot!(values(Some(true), None).await);
}

/// The parameter goes before the setting: what the types without one skip is all that the setting changes.
#[tokio::test]
async fn a_field_refuses_what_the_index_skips() {
    assert_json_snapshot!(values(Some(true), Some(false)).await);
}

#[rstest]
#[case::not_a_flag("long", json!("x"), "Failed to parse value [x] as only [true] or [false] are allowed.")]
#[case::number("date", json!(1), "Failed to parse value [1] as only [true] or [false] are allowed.")]
#[case::null("ip", json!(null), "[ignore_malformed] on mapper [f] of type [ip] must not have a [null] value")]
#[case::point_not_a_flag("geo_point", json!("x"), "Could not convert [f.ignore_malformed] to boolean")]
#[case::keyword("keyword", json!(true), "unknown parameter [ignore_malformed] on mapper [f] of type [keyword]")]
#[case::boolean("boolean", json!(true), "unknown parameter [ignore_malformed] on mapper [f] of type [boolean]")]
#[case::text("text", json!(true), "unknown parameter [ignore_malformed] on mapper [f] of type [text]")]
#[case::object("object", json!(true), "Mapping definition for [f] has unsupported parameters:  [ignore_malformed : true]")]
#[case::nested("nested", json!(true), "Mapping definition for [f] has unsupported parameters:  [ignore_malformed : true]")]
#[tokio::test]
async fn parameters_that_are_refused(
    #[case] kind: &str,
    #[case] value: Value,
    #[case] reason: &str,
) {
    let body =
        json!({"mappings": {"properties": {"f": {"type": kind, "ignore_malformed": value}}}});
    let path = format!("/{}", unique_name("ignore-malformed-refused"));

    let (status, answer) = call("PUT", &path, Some(&body.to_string())).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"]["type"], "mapper_parsing_exception");
    assert_eq!(
        answer["error"]["reason"],
        format!("Failed to parse mapping [_doc]: {reason}")
    );
}

/// The parameter can change on a field that exists, the setting only while the index is closed.
#[tokio::test]
async fn the_parameter_and_the_setting_change() {
    let body = json!({"mappings": {"properties": {
        "n": {"type": "long", "ignore_malformed": "true"},
        "at": {"type": "date", "ignore_malformed": false},
        "g": {"type": "geo_point", "ignore_malformed": true},
    }}});
    let mut t = Transcript::create("ignore-malformed-changes", &body).await;
    let setting = |value: Value| json!({"index.mapping.ignore_malformed": value}).to_string();
    let write = r#"{"n": "x", "at": "x"}"#;
    let mapping = "/{index}/_mapping";
    let settings = "/{index}/_settings";
    let shown = "/{index}/_settings/index.mapping*";
    let steps: Vec<(&str, &str, Option<String>)> = vec![
        ("GET", mapping, None),
        ("PUT", "/{index}/_doc/1", Some(write.to_owned())),
        ("PUT", mapping, Some(r#"{"properties": {"n": {"type": "long"}, "at": {"type": "date", "ignore_malformed": true}}}"#.to_owned())),
        ("GET", mapping, None),
        ("PUT", "/{index}/_doc/1", Some(write.to_owned())),
        ("PUT", settings, Some(setting(json!("x")))),
        ("GET", shown, None),
        ("POST", "/{index}/_close", None),
        ("PUT", settings, Some(setting(json!(true)))),
        ("POST", "/{index}/_open", None),
        ("GET", shown, None),
        ("PUT", "/{index}/_doc/1?filter_path=result", Some(write.to_owned())),
        ("GET", "/{index}/_doc/1?filter_path=_ignored,_source", None),
        ("POST", "/{index}/_close", None),
        ("PUT", settings, Some(setting(json!(null)))),
        ("POST", "/{index}/_open", None),
        ("GET", shown, None),
        ("PUT", "/{index}/_doc/1", Some(write.to_owned())),
    ];
    for (method, path, body) in steps {
        t.send(method, path, body.as_deref()).await;
    }
    let open = json!({"index.mapping.ignore_malformed": true}).to_string();
    let (status, answer) = {
        let answer = t.send("PUT", settings, Some(&open)).await;
        (answer["status"].clone(), answer["error"]["reason"].clone())
    };
    let mut recorded = t.finish().await;

    // The error names the index's random uuid.
    recorded.as_array_mut().unwrap().pop();
    assert_eq!(status, 400);
    let reason = answer.as_str().unwrap();
    assert!(
        reason.starts_with(
            "Can't update non dynamic settings [[index.mapping.ignore_malformed]] for open indices [["
        ),
        "{reason}"
    );
    assert_json_snapshot!(recorded);
}

/// An index with documents that have, or do not have, an `_ignored`.
async fn with_ignored() -> Transcript {
    let body = json!({
        "settings": {"number_of_shards": 1, "index.mapping.ignore_malformed": true},
        "mappings": {"properties": {
            "n": {"type": "long"}, "at": {"type": "date"}, "k": {"type": "keyword"},
            "t": {"type": "text", "fields": {"n": {"type": "long"}}},
            "list": {"type": "nested", "properties": {"x": {"type": "long"}, "y": {"type": "long"}}},
        }},
    });
    let mut t = Transcript::create("ignored", &body).await;
    let documents = [
        json!({"n": ["x", 1, "y"], "at": "zz", "k": "a", "t": "abcd", "list": [{"x": "q", "y": 1}, {"x": 3}]}),
        json!({"n": 5, "k": "a", "t": "12"}),
        json!({"n": "x", "k": "b"}),
    ];
    for (id, document) in documents.iter().enumerate() {
        t.setup(
            "PUT",
            &format!("/{{index}}/_doc/{id}"),
            &document.to_string(),
        )
        .await;
    }
    t
}

/// A document is read the same before and after the refresh that makes it searchable.
#[tokio::test]
async fn a_document_read_by_its_id_names_what_it_ignored() {
    let mut t = with_ignored().await;
    for refreshed in [false, true] {
        if refreshed {
            t.setup("POST", "/{index}/_refresh", "").await;
        }
        t.send("GET", "/{index}/_doc/0", None).await;
        t.send("GET", "/{index}/_doc/1", None).await;
        t.send(
            "POST",
            "/{index}/_mget",
            Some(r#"{"ids": ["0", "1", "2"]}"#),
        )
        .await;
    }
    assert_json_snapshot!(t.finish().await);
}

/// What a search says of `_ignored`: `[id, _ignored]` of each hit, or the error.
#[tokio::test]
async fn searches_find_and_show_what_was_ignored() {
    let mut t = with_ignored().await;
    t.setup("POST", "/{index}/_refresh", "").await;
    let queries = [
        json!({"exists": {"field": "_ignored"}}),
        json!({"term": {"_ignored": "n"}}),
        json!({"term": {"_ignored": {"value": "N", "case_insensitive": true}}}),
        json!({"terms": {"_ignored": ["at", "zz"]}}),
        json!({"match": {"_ignored": "t.n"}}),
        json!({"match_phrase": {"_ignored": "list.x"}}),
        json!({"match_bool_prefix": {"_ignored": "n"}}),
        json!({"match_phrase_prefix": {"_ignored": "n"}}),
        json!({"prefix": {"_ignored": "li"}}),
        json!({"wildcard": {"_ignored": "a*"}}),
        json!({"regexp": {"_ignored": "l.*"}}),
        json!({"range": {"_ignored": {"gte": "o"}}}),
        json!({"query_string": {"query": "_ignored:at"}}),
        json!({"query_string": {"query": "_exists_:_ignored"}}),
        json!({"multi_match": {"query": "n", "fields": ["_ig*"]}}),
        json!({"query_string": {"query": "list.x"}}),
        json!({"bool": {"must_not": {"exists": {"field": "_ignored"}}}}),
        json!({"bool": {"filter": [{"exists": {"field": "n"}}, {"term": {"_ignored": "n"}}]}}),
    ];
    let mut shown = Vec::new();
    for query in queries {
        let body = json!({"_source": false, "query": {"bool": {"filter": query}}, "sort": "_doc"});
        let answer = t
            .send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
        let hits: Option<Vec<Value>> = answer["hits"]["hits"].as_array().map(|hits| {
            hits.iter()
                .map(|hit| json!([hit["_id"], hit["_ignored"]]))
                .collect()
        });
        let error = &answer["error"]["failed_shards"][0]["reason"]["reason"];
        shown.push(json!({"query": query, "hits": hits, "error": error}));
    }
    t.finish().await;
    assert_json_snapshot!(shown);
}

/// Where a hit has its `_ignored`, and what is refused on the field.
#[tokio::test]
async fn hits_and_refusals() {
    let mut t = with_ignored().await;
    t.setup("POST", "/{index}/_refresh", "").await;
    let first = json!({"ids": {"values": ["0"]}});
    let bodies = [
        json!({"query": first, "_source": false, "version": true, "seq_no_primary_term": true}),
        json!({"query": first, "_source": false, "stored_fields": "_none_"}),
        json!({"query": first, "_source": false, "fields": ["n", "at", "t.n", "list.x"], "docvalue_fields": ["n"], "sort": "n"}),
        json!({"query": {"match_all": {}}, "_source": false, "fields": ["*"]}),
        json!({"query": first, "size": 0, "aggs": {"top": {"top_hits": {"_source": false}}}}),
        json!({"_source": false, "query": {"nested": {"path": "list", "query": {"match_all": {}}, "inner_hits": {}}}}),
        json!({"query": first, "sort": "_ignored"}),
        json!({"query": first, "docvalue_fields": ["_ignored"]}),
        json!({"query": first, "collapse": {"field": "_ignored"}}),
        json!({"query": first, "aggs": {"a": {"terms": {"field": "_ignored"}}}}),
    ];
    for body in bodies {
        t.send(
            "POST",
            "/{index}/_search?filter_path=hits.hits,aggregations,error,status",
            Some(&body.to_string()),
        )
        .await;
    }
    for (method, path, body) in [
        ("GET", "/{index}/_field_caps?fields=_ignored", None),
        (
            "PUT",
            "/{index}/_doc/9?filter_path=result",
            Some(r#"{"_ignored": "x"}"#),
        ),
        ("PUT", "/{index}/_doc/9", Some(r#"{"_ignored.a": "x"}"#)),
        (
            "PUT",
            "/{index}/_doc/9?filter_path=result",
            Some(r#"{"o": {"_ignored": 1}}"#),
        ),
        (
            "PUT",
            "/{index}/_mapping",
            Some(r#"{"properties": {"_ignored": {"type": "keyword"}}}"#),
        ),
        ("GET", "/{index}/_mapping", None),
    ] {
        t.send(method, path, body).await;
    }
    assert_json_snapshot!(t.finish().await);
}

/// New fields follow the setting, and a dynamic template's own parameter goes before it.
#[tokio::test]
async fn new_fields_follow_the_setting() {
    let body = json!({
        "settings": {"index": {"mapping": {"ignore_malformed": "true"}}},
        "mappings": {"dynamic_templates": [
            {"strict": {"match": "strict_*", "mapping": {"type": "long", "ignore_malformed": false}}},
        ]},
    });
    let mut t = Transcript::create("ignore-malformed-dynamic", &body).await;
    for document in [
        r#"{"n": 1, "strict_n": 1, "at": "2020-01-01"}"#,
        r#"{"n": "x", "at": "x", "b": {"c": true}}"#,
        r#"{"strict_n": "x"}"#,
        r#"{"b": "x"}"#,
        r#"{"n.a": 1}"#,
        r#"{"b": [{"c": "no"}, {"c": false}]}"#,
    ] {
        t.send(
            "PUT",
            "/{index}/_doc/1?refresh=true&filter_path=error,status,result",
            Some(document),
        )
        .await;
        t.send("GET", "/{index}/_doc/1?filter_path=_ignored,_source", None)
            .await;
    }
    t.send("GET", "/{index}/_mapping", None).await;
    assert_json_snapshot!(t.finish().await);
}
