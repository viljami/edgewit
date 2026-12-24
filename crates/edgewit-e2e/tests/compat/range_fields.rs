//! Fields of ranges: their parameters, and the documents that they take, as OpenSearch 3.10.1 answers (ADR 0224).
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/range/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    transcript::Transcript,
};

const TYPES: [&str; 6] = [
    "integer_range",
    "long_range",
    "float_range",
    "double_range",
    "date_range",
    "ip_range",
];

fn mapping(params: &Value) -> Value {
    json!({"mappings": {"properties": {"r": params}}})
}

async fn create_index(name: &str, body: &Value) {
    let created = put_index(name, Some(body)).await;
    assert_eq!(created.status(), StatusCode::OK, "{body}");
}

/// Merges `params` into a field of the type `kind`.
fn field(kind: &str, params: &Value) -> Value {
    let mut field = params.clone();
    field["type"] = json!(kind);
    field
}

#[tokio::test]
async fn parameters() {
    let taken = [
        json!({"index": false}),
        json!({"doc_values": false}),
        json!({"store": true}),
        json!({"coerce": false}),
        json!({"coerce": true}),
        json!({"boost": 2}),
        json!({"meta": {"a": "b"}}),
        json!({"ignore_malformed": true}),
        json!({"copy_to": "z"}),
        json!({"fields": {"k": {"type": "keyword"}}}),
    ];
    let of_dates = [
        json!({"format": "yyyy"}),
        json!({"format": "strict_date_optional_time||epoch_millis"}),
        json!({"locale": "fi", "format": "MMMM yyyy"}),
    ];
    let of_numbers = [json!({"locale": "fi"})];
    let mut shown = Vec::new();
    let every = TYPES.map(|kind| field(kind, &json!({})));
    let every = every
        .into_iter()
        .chain(taken.iter().map(|params| field("integer_range", params)))
        .chain(
            of_numbers
                .iter()
                .map(|params| field("integer_range", params)),
        )
        .chain(taken.iter().map(|params| field("date_range", params)))
        .chain(of_dates.iter().map(|params| field("date_range", params)));
    for given in every {
        let index = unique_name("range-fields");
        create_index(&index, &mapping(&given)).await;
        let mapped = ok("GET", &format!("/{index}/_mapping"), None).await;
        delete_index_quietly(&index).await;
        let mapped = &mapped[&index]["mappings"]["properties"]["r"];
        shown.push(json!([given, mapped]));
    }
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn refused_parameters() {
    let mut t = Transcript::create("range-fields", &json!({})).await;
    for (kind, params) in [
        ("integer_range", json!({"format": "yyyy"})),
        ("ip_range", json!({"format": "yyyy"})),
        ("date_range", json!({"format": "bb"})),
        ("date_range", json!({"format": ""})),
        ("integer_range", json!({"null_value": 1})),
        ("integer_range", json!({"ignore_above": 3})),
        ("short_range", json!({})),
        ("range", json!({})),
    ] {
        let body = mapping(&field(kind, &params)).to_string();
        t.send("PUT", "/{index}-refused", Some(&body)).await;
    }
    assert_json_snapshot!(t.finish().await);
}

/// What a mapping update may change, and what it may not.
#[rstest]
#[case::integer_range("integer_range")]
#[case::date_range("date_range")]
#[tokio::test]
async fn updates(#[case] kind: &str) {
    let mut t = Transcript::create(
        "range-field-updates",
        &json!({"mappings": {"properties": {"r": {"type": kind}, "strict": {"type": kind, "coerce": false}}}}),
    )
    .await;
    for params in [
        json!({"index": false}),
        json!({"doc_values": false}),
        json!({"store": true}),
        json!({"coerce": false}),
        json!({"boost": 3}),
        json!({"meta": {"a": "b"}}),
        json!({"ignore_malformed": true}),
        json!({}),
    ] {
        let body = json!({"properties": {"r": field(kind, &params)}}).to_string();
        t.send("PUT", "/{index}/_mapping", Some(&body)).await;
    }
    for other in ["long_range", "date", "keyword"] {
        let body = json!({"properties": {"r": {"type": other}}}).to_string();
        t.send("PUT", "/{index}/_mapping", Some(&body)).await;
    }
    let body = json!({"properties": {"strict": {"type": kind}}}).to_string();
    t.send("PUT", "/{index}/_mapping", Some(&body)).await;
    t.send("GET", "/{index}/_mapping", None).await;
    assert_json_snapshot!(format!("updates@{kind}"), t.finish().await);
}

#[tokio::test]
async fn updates_of_formats() {
    let mut t = Transcript::create(
        "range-field-formats",
        &json!({"mappings": {"properties": {"r": {"type": "date_range"}, "y": {"type": "date_range", "format": "yyyy"}}}}),
    )
    .await;
    for (name, params) in [
        ("r", json!({"format": "yyyy"})),
        ("r", json!({"locale": "fi"})),
        ("y", json!({})),
        ("y", json!({"format": "yyyy"})),
    ] {
        let body = json!({"properties": {name: field("date_range", &params)}}).to_string();
        t.send("PUT", "/{index}/_mapping", Some(&body)).await;
    }
    assert_json_snapshot!(t.finish().await);
}

/// Why a document is refused: the error and its first cause, without the place in the body.
fn why(answer: &Value) -> String {
    let error = &answer["error"];
    let cause = &error["caused_by"];
    let reason = cause["reason"].as_str().unwrap_or_default();
    let reason = reason.lines().next().unwrap_or_default();
    let shown = error["reason"].as_str().unwrap_or_default();
    let cause = cause["type"].as_str().unwrap_or_default();
    format!("{shown} <- {cause}: {reason}")
}

/// What each of `values` becomes in a field of the type `kind` with `params`: what `fields` shows, the ignored fields and
/// whether `exists` finds it.
async fn kept(kind: &str, params: &Value, values: &[Value]) -> Vec<Value> {
    let index = unique_name("range-documents");
    create_index(&index, &mapping(&field(kind, params))).await;
    let mut shown = Vec::new();
    for value in values {
        let body = json!({"r": value}).to_string();
        let path = format!("/{index}/_doc/1?refresh=true");
        let (status, answer) = call("PUT", &path, Some(&body)).await;
        if !status.is_success() {
            shown.push(json!([value, why(&answer)]));
            continue;
        }
        let path = format!("/{index}/_search?filter_path=hits.hits.fields,hits.hits._ignored");
        let search = json!({"fields": ["r"], "_source": false}).to_string();
        let (_, hits) = call("POST", &path, Some(&search)).await;
        let exists = json!({"query": {"exists": {"field": "r"}}}).to_string();
        let count = ok("POST", &format!("/{index}/_count"), Some(&exists)).await;
        let hit = &hits["hits"]["hits"][0];
        shown.push(json!([
            value,
            hit["fields"]["r"],
            hit["_ignored"],
            count["count"]
        ]));
    }
    delete_index_quietly(&index).await;
    shown
}

fn integers() -> Vec<Value> {
    vec![
        json!({"gte": 1, "lte": 5}),
        json!({"gt": 1, "lt": 5}),
        json!({"gt": 4, "lt": 5}),
        json!({"gte": 5, "lte": 1}),
        json!({"gt": 2_147_483_647}),
        json!({"lt": -2_147_483_648_i64}),
        json!({"gte": 1}),
        json!({"lte": 1}),
        json!({}),
        json!({"gte": 1.7}),
        json!({"gte": "1.7"}),
        json!({"gte": "3"}),
        json!({"gte": "a"}),
        json!({"gte": ""}),
        json!({"gte": 2_147_483_648_i64}),
        json!({"gte": {"a": 1}}),
        json!({"gte": [1]}),
        json!({"gte": true}),
        json!({"from": 1, "to": 2}),
        json!([{"gte": 1, "lte": 2}, {"gte": 5, "lte": 6}]),
        json!([]),
        json!(null),
        json!([null, {"gte": 1}]),
    ]
}

#[rstest]
#[case::integer_range("integer_range", integers())]
#[case::long_range("long_range", vec![
    json!({"gte": 9_223_372_036_854_775_807_i64}),
    json!({"gte": 9_223_372_036_854_775_808_u64}),
    json!({"gt": 9_223_372_036_854_775_807_i64}),
    json!({"lt": -9_223_372_036_854_775_808_i64}),
    json!({"gte": 1.5}),
    json!({"gte": "9007199254740993", "lte": 9_007_199_254_740_993_i64}),
])]
#[case::float_range("float_range", vec![
    json!({"gte": 1.1, "lt": 2.2}),
    json!({"gte": "NaN"}),
    json!({"gte": "Infinity"}),
    json!({"gte": "x"}),
    json!({"gte": true}),
    json!({"gte": -0.0, "lte": 0}),
    json!({"gte": 2, "lt": 2}),
])]
#[case::double_range("double_range", vec![
    json!({"gte": 1.1, "lt": 2.2}),
    json!({"gte": 1e308}),
    json!({"gte": "1e309"}),
    json!({"gt": "x"}),
    json!({"gte": 2, "lte": 1.5}),
])]
#[case::date_range("date_range", vec![
    json!({"gte": "2020-01-01", "lte": "2020-01-02"}),
    json!({"gt": "2020-01-01", "lt": "2020-01-02"}),
    json!({"gte": 0, "lte": 10}),
    json!({"gte": "now"}),
    json!({"gte": "2020-01-01||/M"}),
    json!({"gte": "2020-01-01||+1d"}),
    json!({"gte": "x"}),
    json!({"gte": ""}),
    json!({"gte": true}),
    json!("2020-01-01"),
    json!({"gte": "2020"}),
    json!({"lte": "2020"}),
    json!({"gte": "2020-01-02", "lte": "2020-01-01"}),
])]
#[case::ip_range("ip_range", vec![
    json!({"gte": "10.0.0.1", "lte": "10.0.0.9"}),
    json!({"gt": "10.0.0.1", "lt": "10.0.0.2"}),
    json!("10.0.0.0/8"),
    json!("10.0.0.7/8"),
    json!("::1/64"),
    json!("::ffff:10.0.0.0/104"),
    json!("10.0.0.0"),
    json!("10.0.0.0/33"),
    json!("10.0.0.0/x"),
    json!("x/8"),
    json!("/8"),
    json!(""),
    json!(5),
    json!({"gte": "x"}),
    json!({"gte": 5}),
    json!({"gt": "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"}),
    json!({"lt": "::"}),
    json!({"gte": "::ffff:1.2.3.4"}),
    json!({"gte": "10.0.0.9", "lte": "10.0.0.1"}),
    json!("1.2.3.0/24/3"),
    json!("10.0.0.0/-1"),
    json!(" 10.0.0.0/8"),
])]
#[tokio::test]
async fn documents(#[case] kind: &str, #[case] values: Vec<Value>) {
    let shown = kept(kind, &json!({}), &values).await;
    assert_json_snapshot!(format!("documents@{kind}"), shown);
}

/// Values that are no range are left out, but not those that OpenSearch cannot read to their end.
#[rstest]
#[case::integer_range("integer_range", vec![
    json!({"gte": 5, "lte": 1}),
    json!({"gte": "a"}),
    json!({"gte": 2_147_483_648_i64}),
    json!({"gte": true}),
    json!({"from": 1}),
    json!([{"gte": "a"}, {"gte": 1, "lte": 2}]),
])]
#[case::date_range("date_range", vec![
    json!({"gte": "x"}),
    json!({"gte": "2020-01-02", "lte": "2020-01-01"}),
])]
#[case::ip_range("ip_range", vec![
    json!("10.0.0.0/33"),
    json!({"gte": "x"}),
    json!({"gte": "10.0.0.9", "lte": "10.0.0.1"}),
    json!({"lt": "::"}),
])]
#[tokio::test]
async fn malformed(#[case] kind: &str, #[case] values: Vec<Value>) {
    let shown = kept(kind, &json!({"ignore_malformed": true}), &values).await;
    assert_json_snapshot!(format!("malformed@{kind}"), shown);
}

#[tokio::test]
async fn without_coercion() {
    let values = [
        json!({"gte": 1, "lte": 5}),
        json!({"gte": 1.7}),
        json!({"gte": "3"}),
        json!({"gte": 3.0}),
        json!({"gte": "a"}),
    ];
    let shown = kept("integer_range", &json!({"coerce": false}), &values).await;
    assert_json_snapshot!(shown);
}

/// A template and an object may have fields of ranges, and `copy_to` cannot fill one.
#[tokio::test]
async fn elsewhere() {
    let mut t = Transcript::create(
        "range-fields",
        &json!({"mappings": {
            "dynamic_templates": [{"t": {"match": "span*", "mapping": {"type": "long_range"}}}],
            "properties": {
                "n": {"type": "nested", "properties": {"r": {"type": "integer_range"}, "k": {"type": "keyword"}}},
                "from": {"type": "ip_range", "copy_to": "to"},
                "to": {"type": "ip_range"},
            },
        }}),
    )
    .await;
    let document = json!({
        "n": [{"k": "a", "r": {"gte": 1, "lte": 3}}, {"k": "b", "r": {"gte": 5, "lte": 7}}],
        "from": "10.0.0.0/8",
    });
    let path = "/{index}/_doc/1?refresh=true";
    t.send("PUT", path, Some(&document.to_string())).await;
    for query in [
        json!({"nested": {"path": "n", "query": {"bool": {"filter": [{"term": {"n.k": "a"}}, {"term": {"n.r": 2}}]}}}}),
        json!({"nested": {"path": "n", "query": {"bool": {"filter": [{"term": {"n.k": "a"}}, {"term": {"n.r": 6}}]}}}}),
        json!({"term": {"to": "10.1.2.3"}}),
    ] {
        let body = json!({"_source": false, "query": query}).to_string();
        t.send(
            "POST",
            "/{index}/_search?filter_path=hits.total",
            Some(&body),
        )
        .await;
    }
    assert_json_snapshot!(t.finish().await);
}
