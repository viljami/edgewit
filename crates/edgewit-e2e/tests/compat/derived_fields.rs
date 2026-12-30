//! Fields whose values scripts give when a search asks for them, as OpenSearch 3.10.1 answers them. ADR 0503 has what
//! Edgewit answers otherwise.
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/derived/>

use std::fmt::Write as _;

use insta::assert_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    script_searches::brief,
    script_updates::line,
};

const LINES: [&str; 3] = [
    "10.0.0.1 GET /a 200 120",
    "10.0.0.2 POST /b/c 404 7",
    "10.0.1.3 GET /a/b 500 33",
];

/// The derived fields of the index, each with its type and its script.
fn derived() -> Value {
    let of_line = |what: &str| {
        format!(
            "if (params._source.line != null) {{ String[] w = params._source.line.splitOnToken(' '); emit({what}); }}"
        )
    };
    let of_date = "if (doc['when'].size() > 0) emit(doc['when'].value.toInstant().toEpochMilli())";
    let object = "if (params._source.o != null) emit('{\"a\":' + params._source.o + ',\"b\":{\"c\":\"x' + params._source.o + '\"},\"d\":[1,2]}')";
    json!({
        "ip": {"type": "ip", "script": of_line("w[0]")},
        "method": {"type": "keyword", "script": of_line("w[1]")},
        "path": {"type": "text", "script": of_line("w[2]")},
        "filtered": {"type": "text", "script": of_line("w[2]"), "prefilter_field": "line"},
        "size": {"type": "long", "script": of_line("Long.parseLong(w[4])")},
        "half": {"type": "double", "script": "emit(doc['n'].value * 0.5)"},
        "tenth": {"type": "float", "script": "emit((float) (doc['n'].value * 0.1))"},
        "many": {"type": "keyword", "script": "emit('a'); emit('b'); emit('a')"},
        "day": {"type": "date", "script": of_date},
        "month": {"type": "date", "format": "yyyy/MM", "script": of_date},
        "big": {"type": "boolean", "script": "emit(doc['n'].value > 2)"},
        "place": {
            "type": "geo_point",
            "script": "if (doc['g'].size() > 0) emit(doc['g'].value.lat, doc['g'].value.lon)",
        },
        "o2": {"type": "object", "script": object, "properties": {"a": "long", "b.c": "keyword"}},
        "times": {"type": "long", "script": {"source": "emit(doc['n'].value * params.by)", "params": {"by": 10}}},
        "text_as_number": {"type": "long", "script": "emit('x')"},
        "skipped": {"type": "long", "script": "emit(doc['zz'].value)", "ignore_malformed": true},
    })
}

/// An index with [`derived`] fields and four documents.
async fn lines() -> String {
    let index = unique_name("derived");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {
            "derived": derived(),
            "properties": {
                "line": {"type": "text"}, "n": {"type": "integer"}, "when": {"type": "date"},
                "g": {"type": "geo_point"}, "o": {"type": "integer"},
                "verb": {"type": "alias", "path": "method"},
            },
        },
    });
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    let mut documents: Vec<Value> = (1..)
        .zip(LINES)
        .map(|(n, line)| json!({"line": line, "n": n, "when": format!("2024-0{n}-01"), "o": n}))
        .collect();
    documents[0]["g"] = json!({"lat": 60.5, "lon": 24.5});
    documents[1]["g"] = json!({"lat": 61.5, "lon": 23.5});
    documents.push(json!({"n": 4}));
    let mut bulk = String::new();
    for (id, document) in (1..).zip(&documents) {
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{document}").unwrap();
    }
    ok("POST", &format!("/{index}/_bulk?refresh=true"), Some(&bulk)).await;
    index
}

/// What each of `searches` answers, which show no source.
async fn answers(searches: Vec<Value>) -> String {
    let index = lines().await;
    let path = format!("/{index}/_search");
    let mut answers = String::new();
    for mut body in searches {
        writeln!(answers, "{body}").unwrap();
        body["_source"] = json!(false);
        let (status, mut answer) = call("POST", &path, Some(&body.to_string())).await;
        let mut shown = brief(&answer);
        if let Some(aggregations) = answer.get_mut("aggregations") {
            shown["aggregations"] = aggregations.take();
        }
        for (hit, place) in answer["hits"]["hits"]
            .as_array()
            .into_iter()
            .flatten()
            .zip(0..)
        {
            if hit["highlight"].is_object() {
                shown["hits"][place]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"highlight": hit["highlight"]}));
            }
        }
        let shown = line((status, shown)).replace(&index, "INDEX");
        writeln!(answers, "  {shown}").unwrap();
    }
    delete_index_quietly(&index).await;
    answers
}

fn queries(queries: Vec<Value>) -> Vec<Value> {
    queries
        .into_iter()
        .map(|query| json!({"query": query}))
        .collect()
}

#[tokio::test]
async fn words_and_numbers_are_found() {
    let found = answers(queries(vec![
        json!({"term": {"ip": "10.0.0.0/24"}}),
        json!({"term": {"method": "GET"}}),
        json!({"term": {"verb": "GET"}}),
        json!({"term": {"method": {"value": "get", "case_insensitive": true, "boost": 3}}}),
        json!({"terms": {"method": ["GET", "POST"], "boost": 2}}),
        json!({"match": {"path": "b"}}),
        json!({"match": {"path": "a b"}}),
        json!({"match": {"path": {"query": "a b", "operator": "and"}}}),
        json!({"match": {"filtered": "a"}}),
        json!({"match_phrase": {"path": "a b"}}),
        json!({"prefix": {"method": "P"}}),
        json!({"wildcard": {"method": "*S*"}}),
        json!({"regexp": {"method": "G.*"}}),
        json!({"range": {"size": {"gte": 30}}}),
        json!({"range": {"half": {"gt": 1}}}),
        json!({"range": {"tenth": {"gte": 0.3}}}),
        json!({"term": {"half": 0.5}}),
        json!({"term": {"times": 20}}),
        json!({"term": {"big": true}}),
        json!({"range": {"day": {"gte": "2024-02-01"}}}),
        json!({"range": {"month": {"gte": "2024-02-01"}}}),
        json!({"term": {"skipped": 1}}),
    ]))
    .await;

    assert_snapshot!("derived_words_and_numbers", found);
}

#[tokio::test]
async fn places_and_objects_are_found() {
    let found = answers(queries(vec![
        json!({"geo_distance": {"distance": "10km", "place": {"lat": 60.5, "lon": 24.5}}}),
        json!({"geo_bounding_box": {"place": {"top_left": "70,0", "bottom_right": "61,30"}}}),
        json!({"geo_shape": {"place": {"shape": {"type": "envelope", "coordinates": [[0, 70], [30, 61]]}}}}),
        json!({"term": {"o2.a": 2}}),
        json!({"term": {"o2.b.c": "x1"}}),
        json!({"term": {"o2.d": 2}}),
        json!({"term": {"o2.zz": 2}}),
        json!({"term": {"o2": "x"}}),
    ]))
    .await;

    assert_snapshot!("derived_places_and_objects", found);
}

#[tokio::test]
async fn derived_fields_are_in_other_queries() {
    let get = json!({"term": {"method": "GET"}});
    let found = answers(queries(vec![
        json!({"bool": {"must": [get], "filter": [{"range": {"n": {"gt": 1}}}], "must_not": [{"term": {"big": false}}]}}),
        json!({"bool": {"should": [get, {"match": {"path": "a b"}}]}}),
        json!({"bool": {"must": [{"match": {"method": "GET"}}, {"range": {"size": {"gt": 50}}}]}}),
        json!({"constant_score": {"filter": get, "boost": 3}}),
        json!({"dis_max": {"queries": [get, {"term": {"n": 2}}], "tie_breaker": 0.5}}),
        json!({"boosting": {"positive": get, "negative": {"term": {"size": 120}}, "negative_boost": 0.5}}),
        json!({"function_score": {"query": get, "functions": [{"filter": {"term": {"ip": "10.0.0.1"}}, "weight": 5}]}}),
        json!({"query_string": {"query": "method:GET"}}),
        json!({"query_string": {"query": "method:GET OR size:7"}}),
        json!({"query_string": {"query": "size:>50"}}),
        json!({"query_string": {"query": "path:\"a b\""}}),
        json!({"simple_query_string": {"query": "GET", "fields": ["method"]}}),
        json!({"multi_match": {"query": "GET", "fields": ["met*", "n"], "lenient": true}}),
        json!({"multi_match": {"query": "a b", "fields": ["path"], "type": "phrase"}}),
        json!({"multi_match": {"query": "GET"}}),
    ]))
    .await;

    assert_snapshot!("derived_in_other_queries", found);
}

#[tokio::test]
async fn what_no_derived_field_has_is_refused() {
    let mut searches = queries(vec![
        json!({"more_like_this": {"fields": ["path"], "like": "a b", "min_term_freq": 1, "min_doc_freq": 1}}),
        json!({"combined_fields": {"query": "GET", "fields": ["path"]}}),
        json!({"intervals": {"path": {"match": {"query": "a"}}}}),
        json!({"term": {"text_as_number": 1}}),
        json!({"term": {"size": "x"}}),
        json!({"span_term": {"path": "a"}}),
        json!({"span_term": {"method": {"value": "GET", "boost": 2}}}),
        json!({"span_term": {"size": 7}}),
        json!({"span_near": {"clauses": [{"span_term": {"path": "a"}}, {"span_term": {"path": "b"}}], "slop": 1}}),
        json!({"span_multi": {"match": {"prefix": {"path": "a"}}}}),
    ]);
    searches.extend([
        json!({"sort": ["path"]}),
        json!({"collapse": {"field": "method"}}),
        json!({"fields": [{"field": "day", "format": "yyyy"}]}),
        json!({"query": {"match": {"path": "a"}}, "highlight": {"fields": {"path": {"type": "fvh"}}}}),
        json!({
            "derived": {"own": {"type": "text", "script": "emit('a')"}},
            "query": {"match": {"own": "a"}}, "highlight": {"fields": {"own": {"type": "plain"}}},
        }),
        json!({"script_fields": {"a": {"script": "doc['method'].value"}}}),
        json!({"script_fields": {"a": {"script": "doc['path'].size()"}}}),
        json!({"script_fields": {"a": {"script": "doc['o2.a'].size()"}}}),
    ]);

    assert_snapshot!("derived_refused", answers(searches).await);
}

#[tokio::test]
async fn hits_have_the_values() {
    let one = json!({"ids": {"values": ["1", "4"]}});
    let get = json!({"term": {"method": "GET"}});
    let found = answers(vec![
        json!({"query": one, "fields": [
            "ip", "method", "verb", "path", "size", "half", "tenth", "many", "day", "month", "big", "place", "o2",
            "o2.a", "o2.b.c", "n",
        ]}),
        json!({"query": one, "fields": ["m*", "o2.*"]}),
        json!({"query": get, "highlight": {"fields": {"method": {}}}}),
        json!({"query": {"match": {"path": "b"}}, "highlight": {"fields": {"path": {}}}}),
        json!({"query": {"match": {"path": "b"}}, "highlight": {"fields": {"path": {"type": "plain"}}}}),
        json!({"query": one, "script_fields": {
            "method": {"script": "doc['method'].size()"}, "size": {"script": "doc['size'].empty"},
            "ip": {"script": "doc['ip'].value"}, "verb": {"script": "doc['verb'].size()"},
            "has": {"script": "[doc.containsKey('day'), doc.containsKey('path'), doc.containsKey('zz')]"},
        }}),
        json!({"query": {"match_all": {}}, "sort": ["size", {"n": "desc"}]}),
        json!({"query": {"match_all": {}}, "post_filter": get}),
        json!({"query": {"match_all": {}}, "rescore": {"window_size": 5, "query": {"rescore_query": get}}}),
        json!({"query": get, "collapse": {"field": "n"}}),
    ])
    .await;

    assert_snapshot!("derived_values_of_hits", found);
}

#[tokio::test]
async fn buckets_and_metrics_count_the_values() {
    let aggregations = [
        json!({"terms": {"field": "many"}}),
        json!({"terms": {"field": "method", "missing": "none"}}),
        json!({"terms": {"field": "method", "include": "G.*"}}),
        json!({"terms": {"field": "size"}}),
        json!({"terms": {"field": "big"}}),
        json!({"terms": {"field": "day"}}),
        json!({"terms": {"field": "ip"}}),
        json!({"terms": {"field": "tenth"}}),
        json!({"terms": {"field": "o2.b.c"}}),
        json!({"rare_terms": {"field": "method"}}),
        json!({"multi_terms": {"terms": [{"field": "method"}, {"field": "size"}]}}),
        json!({"composite": {"sources": [{"a": {"terms": {"field": "method"}}}]}}),
        json!({"histogram": {"field": "size", "interval": 50}}),
        json!({"date_histogram": {"field": "day", "calendar_interval": "month"}}),
        json!({"range": {"field": "size", "ranges": [{"to": 33}]}}),
        json!({"ip_range": {"field": "ip", "ranges": [{"mask": "10.0.0.0/24"}]}}),
        json!({"date_range": {"field": "day", "ranges": [{"from": "2024-02-01"}]}}),
        json!({"missing": {"field": "method"}}),
        json!({"filter": {"term": {"method": "GET"}}}),
        json!({"stats": {"field": "size"}}),
        json!({"max": {"field": "day"}}),
        json!({"cardinality": {"field": "many"}}),
        json!({"value_count": {"field": "many"}}),
        json!({"percentiles": {"field": "size"}}),
        json!({"weighted_avg": {"value": {"field": "size"}, "weight": {"field": "half"}}}),
        json!({"max": {"field": "method"}}),
        json!({"terms": {"field": "path"}}),
        json!({"geo_bounds": {"field": "place"}}),
        json!({"significant_terms": {"field": "method"}}),
        json!({"significant_text": {"field": "path"}}),
    ];
    let bodies = aggregations.map(|aggregation| json!({"size": 0, "aggs": {"a": aggregation}}));

    assert_snapshot!("derived_aggregations", answers(bodies.to_vec()).await);
}

/// A search with the field `a`, and a query for it.
fn own(field: &Value, query: &Value) -> Value {
    json!({"derived": {"a": field}, "query": query, "fields": ["a"], "size": 1})
}

#[tokio::test]
async fn a_search_brings_its_own() {
    let one = json!({"term": {"a": 1}});
    let long = |script: &str| own(&json!({"type": "long", "script": script}), &one);
    let all = json!({"match_all": {}});
    let number = json!({"type": "long", "script": "emit(1)"});
    let mut searches = vec![
        long("emit(1)"),
        long("emit('1')"),
        long("emit(1.5)"),
        long("emit([1])"),
        long("int x = 1"),
        long("emit(1 / 0)"),
        long("emit("),
        own(&json!({"type": "keyword", "script": "emit(1)"}), &one),
        own(
            &json!({"type": "boolean", "script": "emit('zz')"}),
            &json!({"term": {"a": false}}),
        ),
        own(
            &json!({"type": "date", "script": "emit('2024-01-01')"}),
            &json!({"range": {"a": {"gte": 0}}}),
        ),
        own(
            &json!({"type": "ip", "script": "emit('zz')"}),
            &json!({"term": {"a": "1.1.1.1"}}),
        ),
        own(
            &json!({"type": "geo_point", "script": "emit(100.0, 200.0)"}),
            &json!({"geo_distance": {"distance": "1km", "a": "1,1"}}),
        ),
        own(
            &json!({"type": "keyword", "script": "emit('x')", "prefilter_field": "zz"}),
            &json!({"term": {"a": "x"}}),
        ),
        own(
            &json!({"type": "keyword", "script": "emit('x')", "prefilter_field": "n"}),
            &json!({"term": {"a": "x"}}),
        ),
        own(
            &json!({"type": "long", "script": {"id": "no-such-script"}}),
            &one,
        ),
    ];
    for field in [
        json!({"script": "emit(1)"}),
        json!({"type": "integer", "script": "emit(1)"}),
        json!({"type": "long", "script": "emit(1)", "zz": 1}),
        json!(3),
        json!([]),
        json!(null),
        json!({"type": "object", "script": "emit('{}')", "properties": {"b": 1}}),
    ] {
        searches.push(own(&field, &all));
    }
    for derived in [json!([]), json!("a"), json!(null), json!({})] {
        searches.push(json!({"derived": derived, "size": 1}));
    }
    // One of the index with the same name stays.
    searches.push(json!({
        "derived": {"n": {"type": "keyword", "script": "emit('x')"}, "size": number},
        "query": {"term": {"n": 1}}, "fields": ["n", "size"],
    }));

    assert_snapshot!("derived_of_a_search", answers(searches).await);
}

/// What each of `mappings` answers, and how the index shows it.
#[tokio::test]
async fn mappings_have_derived_fields() {
    let index = unique_name("derived-mappings");
    let path = format!("/{index}/_mapping");
    let mut shown = String::new();
    let fields: Map<String, Value> = derived().as_object().unwrap().clone();
    ok(
        "PUT",
        &format!("/{index}"),
        Some(&json!({"mappings": {"derived": fields}}).to_string()),
    )
    .await;
    writeln!(shown, "{}", ok("GET", &path, None).await).unwrap();
    let a = |field: Value| json!({"derived": {"a": field}});
    for update in [
        a(json!({"type": "long"})),
        a(json!({"type": "date", "script": "emit(1L)", "format": "yyyy", "copy_to": "x"})),
        json!({"properties": {"n": {"type": "integer"}, "to": {"type": "keyword", "copy_to": "a"}}}),
        json!({"properties": {"a": {"type": "long"}}}),
        json!({"derived": {"n": {"type": "long"}}}),
        json!({"properties": {"b": {"type": "derived", "script": "emit(1)"}}}),
        a(json!({"script": "emit(1)"})),
        a(json!({"type": "zz"})),
        a(json!({"type": "long", "zz": 1})),
        a(json!({"type": "long", "script": 1})),
        a(json!({"type": "long", "script": null})),
        a(json!({"type": "long", "properties": ["b"]})),
        json!({"derived": [1]}),
        json!({"derived": {"": {"type": "long"}}}),
    ] {
        let answer = line(call("PUT", &path, Some(&update.to_string())).await);
        writeln!(shown, "{update}\n  {answer}").unwrap();
    }
    delete_index_quietly(&index).await;

    assert_snapshot!("derived_mappings", shown.replace(&index, "INDEX"));
}

/// What an index with derived fields answers to other requests.
#[tokio::test]
async fn requests_know_derived_fields() {
    let index = unique_name("derived-requests");
    let mut mappings = json!({
        "derived": derived(),
        "properties": {"n": {"type": "integer"}, "to": {"type": "keyword", "copy_to": "a"}},
    });
    mappings["derived"]["a"] = json!({"type": "date", "script": "emit(1L)", "format": "yyyy"});
    ok(
        "PUT",
        &format!("/{index}"),
        Some(&json!({"mappings": mappings}).to_string()),
    )
    .await;
    let a = |field: Value| json!({"derived": {"a": field}});
    let mut shown = String::new();
    for (method, path, body) in [
        ("GET", "_mapping/field/a,size", None),
        ("GET", "_mapping/field/a?include_defaults=true", None),
        ("GET", "_field_caps?fields=a,size,n", None),
        ("PUT", "_doc/1", Some(json!({"a": "zz"}))),
        ("PUT", "_doc/1", Some(json!({"a": {"b": 1}}))),
        ("PUT", "_doc/1", Some(json!({"a.b": 1}))),
        ("PUT", "_doc/1", Some(json!({"to": "x"}))),
        ("PUT", "_doc/1?refresh=true", Some(json!({"a": [], "n": 1}))),
        (
            "POST",
            "_validate/query?explain=true",
            Some(json!({"query": {"term": {"method": "GET"}}})),
        ),
        (
            "POST",
            "_explain/1",
            Some(json!({"query": {"term": {"many": {"value": "a", "boost": 2}}}})),
        ),
        (
            "POST",
            "_count",
            Some(json!({"query": {"term": {"many": "a"}}})),
        ),
        (
            "POST",
            "_count",
            Some(json!({"derived": {}, "query": {"term": {"many": "a"}}})),
        ),
        (
            "PUT",
            "_settings",
            Some(json!({"index.query.derived_field.enabled": "zz"})),
        ),
        (
            "PUT",
            "_settings",
            Some(json!({"index.query.derived_field.enabled": false})),
        ),
        (
            "POST",
            "_search?filter_path=hits.total",
            Some(json!({"query": {"term": {"many": "a"}}})),
        ),
        ("POST", "_search", Some(json!({"sort": ["many"]}))),
        (
            "POST",
            "_search",
            Some(a(json!({"type": "long", "script": "emit(1)"}))),
        ),
    ] {
        let body = body.map(|body| body.to_string());
        let (status, mut answer) = call(method, &format!("/{index}/{path}"), body.as_deref()).await;
        // They name the node.
        if let Some(error) = answer["error"].as_object_mut() {
            error.remove("failed_shards");
        }
        let answer = line((status, answer));
        writeln!(
            shown,
            "{method} {path} {}\n  {answer}",
            body.unwrap_or_default()
        )
        .unwrap();
    }
    delete_index_quietly(&index).await;

    assert_snapshot!("derived_requests", shown.replace(&index, "INDEX"));
}
