//! Queries, aggregations and `fields` on fields of ranges as OpenSearch 3.10.1 answers them (ADR 0224).
//! <https://docs.opensearch.org/3.10/query-dsl/term/range/>

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::delete_index_quietly,
    shapes::{found, index},
};

const FIELDS: [(&str, &str); 6] = [
    ("i", "integer_range"),
    ("l", "long_range"),
    ("f", "float_range"),
    ("d", "double_range"),
    ("t", "date_range"),
    ("p", "ip_range"),
];

/// A field of each type; one that only doc values, one that only the index and one that nothing finds; a boosted one and one
/// with months in Finnish.
fn properties() -> Value {
    let mut properties = json!({
        "boosted": {"type": "integer_range", "boost": 3},
        "months": {"type": "date_range", "format": "MMMM yyyy", "locale": "fi"},
        "number": {"type": "float"},
    });
    for (name, kind) in FIELDS {
        properties[name] = json!({"type": kind});
        properties[format!("{name}_columns")] = json!({"type": kind, "index": false});
        properties[format!("{name}_index")] = json!({"type": kind, "doc_values": false});
        properties[format!("{name}_neither")] =
            json!({"type": kind, "index": false, "doc_values": false});
    }
    properties["p"]["fields"] = json!({"k": {"type": "keyword"}});
    properties
}

fn documents() -> [(&'static str, Value); 5] {
    let documents = [
        (
            "one",
            json!({
                "i": {"gte": 1, "lte": 10}, "l": {"gte": 1, "lt": 10}, "f": {"gte": 1.5, "lte": 2.5},
                "d": {"gt": 1.5, "lt": 2.5}, "t": {"gte": "2020-01-10", "lte": "2020-03-05"}, "p": "10.0.0.0/8",
            }),
        ),
        (
            "two",
            json!({
                "i": [{"gte": 3, "lte": 4}, {"gte": 20, "lte": 30}], "l": {"gte": 5}, "f": {"lte": 0},
                "d": {"gte": -3}, "t": {"gt": "2020-02-01T10:00:00Z", "lt": "2020-02-01T20:00:00Z"}, "p": "::/120",
            }),
        ),
        (
            "open",
            json!({
                "i": {"lt": 0}, "l": {}, "f": {}, "d": {}, "t": {"gte": "2021-01-01"}, "p": "0.0.0.0/0",
            }),
        ),
        ("none", json!({})),
        (
            "point",
            json!({
                "i": {"gte": 7, "lte": 7}, "l": {"gte": 7, "lte": 7}, "f": {"gte": 2, "lte": 2},
                "d": {"gte": 2, "lte": 2}, "t": {"gte": "2020-02-01", "lte": "2020-02-01"}, "p": "10.0.0.5/32",
            }),
        ),
    ];
    documents.map(|(id, mut document)| {
        for (name, _) in FIELDS {
            let Some(value) = document.get(name).cloned() else {
                continue;
            };
            for suffix in ["columns", "index", "neither"] {
                document[format!("{name}_{suffix}")] = value.clone();
            }
        }
        if id == "one" {
            document["boosted"] = document["i"].clone();
            document["months"] = json!({"gte": "helmikuuta 2020"});
        }
        (id, document)
    })
}

async fn world() -> String {
    index(properties(), documents()).await
}

/// What each of `queries` finds.
async fn answers(queries: &[Value]) -> Vec<Value> {
    let index = world().await;
    let mut shown = Vec::new();
    for query in queries {
        shown.push(json!([query.to_string(), found(&index, query).await]));
    }
    delete_index_quietly(&index).await;
    shown
}

fn integers() -> Vec<Value> {
    vec![
        json!({"gte": 7, "lte": 8}),
        json!({"gt": 10, "lt": 11}),
        json!({"gt": 10}),
        json!({"lt": 20}),
        json!({"gte": 3, "lte": 30}),
        json!({"gte": 8, "lte": 7}),
        json!({"gt": 7, "lt": 7}),
        json!({"gt": 7, "lt": 8}),
        json!({}),
        json!({"gte": 1.5}),
        json!({"gte": "7", "lte": "7"}),
        json!({"gte": "a"}),
        json!({"gte": 3_000_000_000_i64}),
        json!({"gt": 2_147_483_647}),
        json!({"gte": ""}),
        json!({"from": 7, "to": 8, "include_lower": false}),
        json!({"from": 6, "to": 7, "include_upper": false}),
        json!({"gte": 7, "boost": 2}),
    ]
}

/// The documents with a range that meets, lies in or holds that of the query.
#[rstest]
#[case::integer_range("i", integers())]
#[case::long_range("l", vec![
    json!({"gte": 7, "lte": 8}),
    json!({"gt": 9}),
    json!({"gt": 9_223_372_036_854_775_807_i64}),
    json!({"gte": 1.5}),
])]
#[case::float_range("f", vec![
    json!({"gte": 2.5}),
    json!({"gt": 2.5}),
    json!({"gte": 2.500_000_1}),
    json!({"lt": -1e30}),
])]
#[case::double_range("d", vec![
    json!({"gte": 2.5}),
    json!({"lte": 1.5}),
    json!({"gte": 2, "lte": 2}),
])]
#[case::date_range("t", vec![
    json!({"gte": "2020-02-01", "lte": "2020-02-01"}),
    json!({"gt": "2020-02-01"}),
    json!({"lt": "2020-02-01"}),
    json!({"gte": "2020-02-01||/M", "lte": "2020-02-01||/M"}),
    json!({"gte": "01/02/2020", "lte": "01/02/2020", "format": "dd/MM/yyyy"}),
    json!({"gte": "2020-02-01T12:00:00", "lte": "2020-02-01T12:00:00", "time_zone": "+05:00"}),
    json!({"gte": "now"}),
    json!({"gte": 0, "lte": 10}),
    json!({"gte": "2020-02-02", "lte": "2020-02-01"}),
    json!({"lte": "2020-02"}),
])]
#[case::ip_range("p", vec![
    json!({"gte": "10.0.0.5", "lte": "10.0.0.6"}),
    json!({"gt": "10.255.255.255"}),
    json!({"lte": "::5"}),
    json!({"gte": "10.0.0.0/8"}),
    json!({"gte": "x"}),
    json!({"gte": "10.0.0.6", "lte": "10.0.0.5"}),
])]
#[tokio::test]
async fn relations(#[case] field: &str, #[case] ranges: Vec<Value>) {
    let mut queries = Vec::new();
    for range in &ranges {
        queries.push(json!({"range": {field: range}}));
        for relation in ["within", "contains", "intersects"] {
            let mut range = range.clone();
            range["relation"] = json!(relation);
            queries.push(json!({"range": {field: range}}));
        }
    }
    let shown = answers(&queries).await;
    assert_json_snapshot!(format!("relations@{field}"), shown);
}

/// The index is what queries search; doc values alone are enough for `exists`.
#[tokio::test]
async fn parameters() {
    let bounds = json!({
        "i": {"gte": 7, "lte": 8}, "l": {"gte": 7, "lte": 8}, "f": {"gte": 2.5}, "d": {"gte": 2.5},
        "t": {"gte": "2020-02-01"}, "p": {"gte": "10.0.0.5", "lte": "10.0.0.6"},
    });
    let mut queries = Vec::new();
    for (name, _) in FIELDS {
        for suffix in ["columns", "index", "neither"] {
            let field = format!("{name}_{suffix}");
            let mut range = bounds[name].clone();
            queries.push(json!({"range": {&field: range}}));
            range["relation"] = json!("contains");
            queries.push(json!({"range": {&field: range}}));
            queries.push(json!({"range": {&field: {}}}));
            queries.push(json!({"exists": {"field": field}}));
            queries.push(json!({"term": {field: bounds[name]["gte"]}}));
        }
    }
    assert_json_snapshot!(answers(&queries).await);
}

#[tokio::test]
async fn relation() {
    let mut queries = Vec::new();
    for relation in [
        json!("CONTAINS"),
        json!("Within"),
        json!("disjoint"),
        json!("crosses"),
        json!("x"),
        json!(1),
    ] {
        for field in ["i", "number"] {
            queries.push(json!({"range": {field: {"gte": 7, "relation": relation}}}));
        }
    }
    assert_json_snapshot!(answers(&queries).await);
}

#[tokio::test]
async fn other_queries() {
    let shown = answers(&[
        json!({"term": {"i": 7}}),
        json!({"term": {"i": "7"}}),
        json!({"term": {"i": {"value": 7, "boost": 4}}}),
        json!({"term": {"i": 7.5}}),
        json!({"term": {"i": "x"}}),
        json!({"terms": {"i": [7, 25]}}),
        json!({"terms": {"i": []}}),
        json!({"term": {"boosted": 7}}),
        json!({"match": {"boosted": 7}}),
        json!({"range": {"boosted": {"gte": 7, "boost": 2}}}),
        json!({"match": {"i": "7"}}),
        json!({"match": {"i": {"query": "x", "lenient": true}}}),
        json!({"match": {"i": {"query": "7 8"}}}),
        json!({"match_phrase": {"i": "7"}}),
        json!({"match_phrase_prefix": {"i": "7"}}),
        json!({"match_bool_prefix": {"i": "7"}}),
        json!({"prefix": {"i": "7"}}),
        json!({"wildcard": {"i": "7"}}),
        json!({"regexp": {"i": "7"}}),
        json!({"fuzzy": {"i": "7"}}),
        json!({"term": {"t": "2020-02-01"}}),
        json!({"term": {"t": "2020-02"}}),
        json!({"match": {"t": "2020-02-01"}}),
        json!({"term": {"p": "10.0.0.5"}}),
        json!({"term": {"p": "10.0.0.0/8"}}),
        json!({"terms": {"p": ["10.0.0.5", "::2"]}}),
        json!({"term": {"p.k": "10.0.0.0/8"}}),
        json!({"query_string": {"query": "i:7"}}),
        json!({"query_string": {"query": "i:[7 TO 8]"}}),
        json!({"query_string": {"query": "t:[2020-02-01 TO 2020-02-02]"}}),
        json!({"query_string": {"query": "p:10.0.0.5"}}),
        json!({"query_string": {"query": "i:*"}}),
        json!({"query_string": {"query": "i:7*"}}),
        json!({"simple_query_string": {"query": "7", "fields": ["i"]}}),
        json!({"multi_match": {"query": "7", "fields": ["i", "l"]}}),
        json!({"term": {"months": "maaliskuuta 2020"}}),
        json!({"range": {"months": {"lte": "tammikuuta 2020"}}}),
        json!({"exists": {"field": "i"}}),
    ])
    .await;
    assert_json_snapshot!(shown);
}

/// The aggregations that count values take fields of ranges, and the others name the type that they do not take.
#[tokio::test]
async fn aggregations() {
    let index = world().await;
    let mut shown = Vec::new();
    let named = [
        "value_count",
        "cardinality",
        "missing",
        "terms",
        "min",
        "avg",
        "stats",
        "percentiles",
        "geo_bounds",
        "median_absolute_deviation",
    ];
    let named = named
        .iter()
        .flat_map(|name| ["i", "t", "p"].map(|field| json!({*name: {"field": field}})));
    for agg in named.chain([
        json!({"value_count": {"field": "i_index"}}),
        json!({"missing": {"field": "i_index"}}),
        json!({"value_count": {"field": "i", "missing": 1}}),
        json!({"filter": {"term": {"i": 7}}}),
        json!({"range": {"field": "i", "ranges": [{"to": 5}]}}),
        json!({"date_range": {"field": "t", "ranges": [{"to": "2020"}]}}),
    ]) {
        let body = json!({"size": 0, "aggs": {"a": agg}}).to_string();
        let (_, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        let cause = &answer["error"]["root_cause"][0]["reason"];
        let answer = if cause.is_null() {
            &answer["aggregations"]["a"]
        } else {
            cause
        };
        shown.push(json!([agg.to_string(), answer]));
    }
    delete_index_quietly(&index).await;
    assert_json_snapshot!(shown);
}

/// Each query as `_validate/query` shows it.
#[tokio::test]
async fn explanations() {
    let index = world().await;
    let mut shown = Vec::new();
    for query in [
        json!({"range": {"i": {"gte": 7}}}),
        json!({"range": {"i": {"gt": 7, "lt": 20, "relation": "within"}}}),
        json!({"range": {"i": {"gt": 7, "lt": 8}}}),
        json!({"range": {"i": {}}}),
        json!({"range": {"i": {"gte": 7, "boost": 2}}}),
        json!({"range": {"i_index": {"gte": 7}}}),
        json!({"range": {"l": {"lt": 7}}}),
        json!({"range": {"f": {"gt": 7, "relation": "contains"}}}),
        json!({"range": {"d": {"gt": 7}}}),
        json!({"range": {"t": {"gte": "2020-01-01", "lte": "2020-01-01"}}}),
        json!({"range": {"p": {"gte": "10.0.0.1"}}}),
        json!({"term": {"i": 7}}),
        json!({"term": {"boosted": 7}}),
        json!({"terms": {"i": [8, 7, "7"]}}),
        json!({"match": {"i": {"query": "7", "boost": 2}}}),
        json!({"bool": {"filter": {"term": {"i": 7}}}}),
        json!({"query_string": {"query": "i:[7 TO 8}"}}),
        json!({"exists": {"field": "i"}}),
        json!({"exists": {"field": "i_index"}}),
    ] {
        let path = format!("/{index}/_validate/query?explain=true");
        let answer = ok("POST", &path, Some(&json!({"query": query}).to_string())).await;
        shown.push(json!([
            query.to_string(),
            answer["explanations"][0]["explanation"]
        ]));
    }
    delete_index_quietly(&index).await;
    assert_json_snapshot!(shown);
}

/// `fields` shows the ends as the document gives them, dates in the format of the field or of the search.
#[tokio::test]
async fn shown_values() {
    let index = world().await;
    let mut shown = Vec::new();
    for fields in [
        json!(["i", "l", "f", "d", "t", "p"]),
        json!([{"field": "t", "format": "dd.MM.yyyy"}]),
        json!(["months"]),
    ] {
        let body = json!({"_source": false, "fields": fields, "sort": ["_doc"]}).to_string();
        let path = format!("/{index}/_search?filter_path=hits.hits._id,hits.hits.fields");
        let answer = ok("POST", &path, Some(&body)).await;
        shown.push(json!([fields, answer["hits"]["hits"]]));
    }
    let caps = ok("GET", &format!("/{index}/_field_caps?fields=i*,t,p"), None).await;
    delete_index_quietly(&index).await;
    assert_json_snapshot!(json!({"fields": shown, "field_caps": caps["fields"]}));
}
