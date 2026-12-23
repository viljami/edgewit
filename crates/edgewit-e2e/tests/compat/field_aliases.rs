//! Field aliases, other names for a field, as OpenSearch 3.10.1 answers them (ADR 0182).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/alias/>

use insta::{assert_json_snapshot, with_settings};
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

fn alias(path: &str) -> Value {
    json!({"type": "alias", "path": path})
}

fn mappings() -> Value {
    json!({"properties": {
        "t": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
        "k": {"type": "keyword"},
        "n": {"type": "long"},
        "d": {"type": "date"},
        "g": {"type": "geo_point"},
        "o": {"type": "nested", "properties": {"k": {"type": "keyword"}, "n": {"type": "long"}, "ak": alias("o.k"), "an": alias("o.n")}},
        "at": alias("t"),
        "ar": alias("t.raw"),
        "ak": alias("k"),
        "an": alias("n"),
        "ad": alias("d"),
        "ag": alias("g"),
        "in": {"properties": {"ak": alias("k")}},
    }})
}

/// An index with [`mappings`] and three documents, the last without values.
async fn index() -> String {
    let name = unique_name("field-aliases");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": mappings()});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let documents = [
        json!({"t": "quick brown", "k": "x", "n": 1, "d": "2020-01-01", "g": "1,2", "o": [{"k": "a", "n": 2}, {"k": "b", "n": 1}]}),
        json!({"t": "brown fox", "k": "y", "n": 2, "d": "2021-01-01", "o": {"k": "a", "n": 3}}),
        json!({"at": []}),
    ];
    let mut lines = String::new();
    for (id, source) in documents.iter().enumerate() {
        let action = json!({"index": {"_id": (id + 1).to_string()}});
        lines.push_str(&[action.to_string(), source.to_string(), String::new()].join("\n"));
    }
    let written = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    assert_eq!(written["errors"], false, "{written}");
    name
}

/// What `answer` says without what differs from run to run: its error's type and reason, with its cause.
fn error(answer: &Value) -> Value {
    let one = |error: &Value| json!([error["type"], error["reason"]]);
    let error = &answer["error"];
    json!({"error": one(&error["root_cause"][0]), "caused_by": one(&error["caused_by"])})
}

/// The hits of `body`, with what each shows but its index, and the aggregations.
async fn search(index: &str, body: &Value) -> Value {
    let path = format!("/{index}/_search");
    let (_, mut answer) = call("POST", &path, Some(&body.to_string())).await;
    if answer.get("error").is_some() {
        let cause = &answer["error"]["root_cause"][0];
        return json!([cause["type"], cause["reason"]]);
    }
    strip(&mut answer);
    json!({"hits": answer["hits"]["hits"], "aggregations": answer["aggregations"], "suggest": answer["suggest"]})
}

/// Takes the index names out of `answer`.
fn strip(answer: &mut Value) {
    match answer {
        Value::Object(fields) => {
            fields.remove("_index");
            fields.values_mut().for_each(strip);
        }
        Value::Array(items) => items.iter_mut().for_each(strip),
        _ => {}
    }
}

#[rstest]
#[case::no_path(json!({"a": {"type": "alias"}}))]
#[case::nothing(json!({"a": alias("nope")}))]
#[case::itself(json!({"a": alias("a")}))]
#[case::another_alias(json!({"k": {"type": "keyword"}, "a": alias("k"), "b": alias("a")}))]
#[case::another_parameter(json!({"k": {"type": "keyword"}, "a": {"type": "alias", "path": "k", "foo": 1}}))]
#[case::a_number(json!({"a": {"type": "alias", "path": 5}}))]
#[case::an_object(json!({"o": {"properties": {"k": {"type": "keyword"}}}, "a": alias("o")}))]
#[case::into_nested(json!({"o": {"type": "nested", "properties": {"k": {"type": "keyword"}}}, "a": alias("o.k")}))]
#[case::out_of_nested(json!({"o": {"type": "nested", "properties": {"a": alias("k")}}, "k": {"type": "keyword"}}))]
#[case::a_multi_field(json!({"t": {"type": "text", "fields": {"a": alias("t")}}}))]
#[tokio::test]
async fn mappings_refuse_an_alias_of_no_field(#[case] properties: Value) {
    let name = unique_name("field-aliases");
    let body = json!({"mappings": {"properties": properties}});
    let (status, answer) = call("PUT", &format!("/{name}"), Some(&body.to_string())).await;
    assert_eq!(status, 400, "{answer}");
    let suffix = std::thread::current().name().unwrap_or_default().to_owned();
    let suffix = suffix.rsplit("::").next().unwrap_or_default();
    with_settings!({snapshot_suffix => suffix, description => properties.to_string()}, {
        assert_json_snapshot!(json!([answer["error"]["type"], answer["error"]["reason"]]));
    });
}

#[tokio::test]
async fn updates_may_only_move_an_alias() {
    let name = index().await;
    let mut shown = Vec::new();
    for properties in [
        json!({"ak": alias("n")}),
        json!({"new": alias("k")}),
        json!({"new": alias("nope")}),
        json!({"ak": {"type": "keyword"}}),
        json!({"k": alias("n")}),
        json!({"ak": {"properties": {"x": {"type": "keyword"}}}}),
    ] {
        let body = json!({"properties": properties}).to_string();
        let (status, answer) = call("PUT", &format!("/{name}/_mapping"), Some(&body)).await;
        shown.push(json!([
            properties,
            status.as_u16(),
            answer["error"]["type"],
            answer["error"]["reason"]
        ]));
    }
    let mapped = ok("GET", &format!("/{name}/_mapping"), None).await;
    shown.push(mapped[&name].clone());
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn documents_have_no_value_for_an_alias() {
    let name = index().await;
    let mut shown = Vec::new();
    for source in [
        json!({"an": 3}),
        json!({"an": null}),
        json!({"an": [3]}),
        json!({"an": [[], []]}),
        json!({"an": [null]}),
        json!({"at": {"x": 1}}),
        json!({"in": {"ak": "z"}}),
        json!({"in.ak": "z"}),
        json!({"o": {"ak": "z"}}),
    ] {
        let (status, answer) =
            call("PUT", &format!("/{name}/_doc/9"), Some(&source.to_string())).await;
        shown.push(json!([source, status.is_success(), error(&answer)]));
    }
    let body = json!({"doc": {"ak": "q"}}).to_string();
    let (_, answer) = call("POST", &format!("/{name}/_update/1"), Some(&body)).await;
    shown.push(error(&answer));
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn queries_ask_the_target() {
    let name = index().await;
    let nested = |query: Value| json!({"nested": {"path": "o", "query": query, "inner_hits": {"sort": ["o.an"], "highlight": {"fields": {"o.ak": {}}}, "docvalue_fields": ["o.ak"]}}});
    let mut shown = Vec::new();
    for query in [
        json!({"match": {"at": "brown"}}),
        json!({"term": {"ak": "x"}}),
        json!({"terms": {"ak": ["x", "y"]}}),
        json!({"range": {"an": {"gte": 2}}}),
        json!({"range": {"ad": {"gte": "2021"}}}),
        json!({"exists": {"field": "ak"}}),
        json!({"exists": {"field": "at"}}),
        json!({"exists": {"field": "in"}}),
        json!({"match_phrase": {"at": "quick brown"}}),
        json!({"match_phrase_prefix": {"at": "quick br"}}),
        json!({"match_bool_prefix": {"at": "quick br"}}),
        json!({"prefix": {"ak": "x"}}),
        json!({"wildcard": {"ar": "*fox"}}),
        json!({"regexp": {"ak": "[xy]"}}),
        json!({"fuzzy": {"at": "fix"}}),
        json!({"geo_distance": {"distance": "1km", "ag": "1,2"}}),
        json!({"multi_match": {"query": "fox", "fields": ["at", "t"]}}),
        json!({"multi_match": {"query": "brown", "fields": ["at", "t"], "type": "most_fields"}}),
        json!({"multi_match": {"query": "brown", "fields": ["*t^2"], "type": "most_fields"}}),
        json!({"multi_match": {"query": "brown fox", "fields": ["at", "ar"], "type": "cross_fields"}}),
        json!({"query_string": {"query": "at:fox"}}),
        json!({"query_string": {"query": "in.ak:x"}}),
        json!({"query_string": {"query": "an:[2 TO *]"}}),
        json!({"query_string": {"query": "ad:2020-01-01", "time_zone": "+01:00"}}),
        json!({"query_string": {"query": "_exists_:ak"}}),
        json!({"query_string": {"query": "fox"}}),
        json!({"query_string": {"query": "fo*", "fields": ["at", "ar"]}}),
        json!({"simple_query_string": {"query": "fox", "fields": ["at"]}}),
        json!({"function_score": {"field_value_factor": {"field": "an", "missing": 1}}}),
        json!({"function_score": {"linear": {"an": {"origin": 1, "scale": 2}}}}),
        json!({"bool": {"must": [{"match": {"at": "brown"}}], "filter": [{"term": {"ak": "y"}}], "must_not": [{"term": {"an": 1}}]}}),
        json!({"term": {"at": {"value": "fox", "_name": "named"}}}),
        nested(json!({"term": {"o.ak": "a"}})),
        nested(json!({"match": {"o.ak": "b"}})),
    ] {
        let found = search(&name, &json!({"query": query, "_source": false})).await;
        shown.push(json!([
            query,
            found["hits"]
                .as_array()
                .map_or(found.clone(), |hits| hits.clone().into())
        ]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn searches_show_the_values_under_the_alias() {
    let name = index().await;
    let brown = json!({"match": {"at": "brown"}});
    let mut shown = Vec::new();
    for body in [
        json!({"query": brown, "highlight": {"fields": {"at": {}}}}),
        json!({"query": brown, "highlight": {"fields": {"t": {}}}}),
        json!({"query": brown, "highlight": {"fields": {"*": {}}}}),
        json!({"query": brown, "highlight": {"fields": {"a*": {}}, "require_field_match": false}}),
        json!({"query": {"term": {"ar": "brown fox"}}, "highlight": {"fields": {"ar": {}}}}),
        json!({"sort": ["an"], "fields": ["an", "at", "a*", "in.ak"], "docvalue_fields": ["ak", {"field": "ad", "format": "yyyy"}]}),
        json!({"sort": [{"ak": "desc"}], "search_after": ["y"]}),
        json!({"sort": [{"ad": {"order": "asc", "format": "yyyy", "missing": "_first"}}]}),
        json!({"sort": ["at"]}),
        json!({"docvalue_fields": ["at"]}),
        json!({"query": {"exists": {"field": "ak"}}, "collapse": {"field": "ak"}, "sort": ["an"]}),
        json!({"stored_fields": ["ak"]}),
        json!({"_source": ["ak", "k"]}),
        json!({"query": brown, "rescore": {"window_size": 5, "query": {"rescore_query": {"match": {"at": "fox"}}}}}),
        json!({"query": brown, "post_filter": {"term": {"ak": "x"}}}),
        json!({"size": 0, "suggest": {"s": {"text": "brwn", "term": {"field": "at"}}}}),
    ] {
        let mut asked = body.clone();
        if asked.get("_source").is_none() {
            asked["_source"] = false.into();
        }
        let found = search(&name, &asked).await;
        shown.push(json!([body, found]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn aggregations_read_the_target() {
    let name = index().await;
    let mut shown = Vec::new();
    for agg in [
        json!({"terms": {"field": "ak"}, "aggs": {"m": {"max": {"field": "an"}}, "h": {"top_hits": {"_source": false, "sort": ["an"], "docvalue_fields": ["ak"]}}}}),
        json!({"terms": {"field": "at"}}),
        json!({"sum": {"field": "an"}}),
        json!({"weighted_avg": {"value": {"field": "an"}, "weight": {"field": "an"}}}),
        json!({"cardinality": {"field": "in.ak"}}),
        json!({"date_histogram": {"field": "ad", "calendar_interval": "year"}}),
        json!({"range": {"field": "an", "ranges": [{"from": 2}]}}),
        json!({"composite": {"sources": [{"k": {"terms": {"field": "ak"}}}, {"n": {"histogram": {"field": "an", "interval": 1}}}]}}),
        json!({"multi_terms": {"terms": [{"field": "ak"}, {"field": "an"}]}}),
        json!({"missing": {"field": "ak"}}),
        json!({"filter": {"term": {"ak": "x"}}}),
        json!({"filters": {"filters": {"f": {"match": {"at": "fox"}}}}}),
        json!({"nested": {"path": "o"}, "aggs": {"k": {"terms": {"field": "o.ak"}}}}),
    ] {
        let found = search(&name, &json!({"size": 0, "aggs": {"a": agg}})).await;
        let answer = found["aggregations"].get("a").cloned().unwrap_or(found);
        shown.push(json!([agg, answer]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn other_apis_know_the_alias() {
    let name = index().await;
    let query = json!({"query": {"match": {"at": "brown"}}}).to_string();
    let caps = ok("GET", &format!("/{name}/_field_caps?fields=a*,in.*"), None).await;
    let valid = ok(
        "POST",
        &format!("/{name}/_validate/query?explain=true"),
        Some(&query),
    )
    .await;
    let explained = ok("POST", &format!("/{name}/_explain/1"), Some(&query)).await;
    let explained = explained["explanation"]["description"].as_str();
    let (weight, _) = explained.and_then(|text| text.split_once(" in ")).unwrap();
    let count = ok("POST", &format!("/{name}/_count"), Some(&query)).await;
    let text = json!({"field": "at", "text": "A B"}).to_string();
    let analyzed = ok("POST", &format!("/{name}/_analyze"), Some(&text)).await;
    let deleted = ok(
        "POST",
        &format!("/{name}/_delete_by_query?refresh=true"),
        Some(&query),
    )
    .await;
    assert_json_snapshot!(json!({
        "field_caps": caps["fields"],
        "validate": valid["explanations"][0]["explanation"],
        "explain": weight,
        "count": count["count"],
        "analyze": analyzed["tokens"],
        "deleted": deleted["deleted"],
    }));
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn a_suggester_completes_the_texts_of_the_target() {
    let name = unique_name("field-aliases");
    let body = json!({"mappings": {"properties": {"c": {"type": "completion"}, "ac": alias("c")}}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let path = format!("/{name}/_doc/1?refresh=true");
    let (status, _) = call("PUT", &path, Some(r#"{"c": "quick fox"}"#)).await;
    assert_eq!(status, StatusCode::CREATED);
    let mut shown = Vec::new();
    for field in ["c", "ac"] {
        let completion = json!({"field": field});
        let body = json!({"suggest": {"s": {"prefix": "qu", "completion": completion}}});
        shown.push(search(&name, &body).await["suggest"].clone());
    }
    let refused = json!({"suggest": {"s": {"prefix": "qu", "completion": {"field": "none"}}}});
    shown.push(search(&name, &refused).await);
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}
