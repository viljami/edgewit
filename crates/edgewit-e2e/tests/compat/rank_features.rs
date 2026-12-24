//! `rank_feature` and `rank_features` as OpenSearch 3.10.1 answers them (ADR 0233).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/rank/>
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/rank-feature/>
//!
//! OpenSearch finds nothing through an alias of such a field: what Edgewit does there is in the tests of `edgewit-core`.

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const TYPES: [&str; 2] = ["rank_feature", "rank_features"];

fn refusal(answer: &Value) -> Value {
    let error = &answer["error"];
    json!([
        error["type"],
        error["reason"],
        error["root_cause"][0]["type"],
        error["root_cause"][0]["reason"]
    ])
}

/// What `answer` shows under `path`, or why it is an error.
fn shown((status, answer): (StatusCode, Value), path: &str) -> Value {
    if status.is_success() {
        answer.pointer(path).cloned().unwrap_or_default()
    } else {
        refusal(&answer)
    }
}

/// An index with fields of both types and seven documents.
async fn index() -> String {
    let name = unique_name("rank-features");
    let body = json!({
        "settings": {"number_of_shards": 1},
        "mappings": {"properties": {
            "f": {"type": "rank_feature"},
            "less": {"type": "rank_feature", "positive_score_impact": false},
            "s": {"type": "rank_features"},
            "fewer": {"type": "rank_features", "positive_score_impact": false},
            "k": {"type": "keyword", "fields": {"r": {"type": "rank_feature"}}},
            "o": {"properties": {"f": {"type": "rank_feature"}}},
            "n": {"type": "long", "copy_to": "copied"},
            "copied": {"type": "rank_feature"},
            "x": {"type": "nested", "properties": {"f": {"type": "rank_feature"}}},
            "t": {"type": "text"},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let documents = [
        json!({"f": 3, "less": 4, "s": {"a": 1.5, "b": 20}, "fewer": {"a": 2}, "t": "one"}),
        json!({"f": "10.7", "less": 0.1, "s": {"a": "7", "b": null, "c.d": 3}, "k": "5"}),
        json!({"f": 0.123_456_789, "s": {}, "fewer": {"a": 0.3}, "o": {"f": 5}, "n": 4}),
        json!({"f": null, "less": null, "t": "one"}),
        json!({"f": [12_345.678], "s": [{"a": 30}, {"b": 2}]}),
        json!({"x": [{"f": 1}, {"f": 2}], "k": "7"}),
        json!({"f": [null, 1], "x": [{"f": 100}, {"f": 50}], "k": "7.5"}),
    ];
    for (id, document) in documents.iter().enumerate() {
        let path = format!("/{name}/_doc/{id}?refresh=true");
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    name
}

async fn answers(name: &str, bodies: Vec<Value>) -> Vec<Value> {
    let mut out = Vec::new();
    for body in bodies {
        let path = format!("/{name}/_search?_source=false&size=20");
        let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
        let said = if status == StatusCode::OK {
            hits(&answer)
        } else {
            refusal(&answer)
        };
        out.push(json!([body, said]));
    }
    out
}

/// The hits, those with equal scores by id.
fn hits(answer: &Value) -> Value {
    let mut hits = answer["hits"]["hits"].as_array().unwrap().clone();
    let score = |hit: &Value| hit["_score"].as_f64().unwrap_or_default();
    hits.sort_by(|a, b| {
        let by_id = || a["_id"].as_str().cmp(&b["_id"].as_str());
        score(b).total_cmp(&score(a)).then_with(by_id)
    });
    let shown = hits.iter();
    shown
        .map(|hit| json!([hit["_id"], hit["_score"], hit["fields"]]))
        .collect()
}

async fn queries(name: &str, queries: Vec<Value>) -> Vec<Value> {
    let bodies = queries.into_iter().map(|query| json!({ "query": query }));
    answers(name, bodies.collect()).await
}

/// A `rank_feature` query on `field` with `more`.
fn ranked(field: &str, more: &Value) -> Value {
    let mut query = json!({ "field": field });
    let more = more.as_object().unwrap().clone();
    query.as_object_mut().unwrap().extend(more);
    json!({ "rank_feature": query })
}

#[tokio::test]
async fn parameters() {
    let mut said = Vec::new();
    for kind in TYPES {
        for (param, value) in [
            ("positive_score_impact", json!(false)),
            ("positive_score_impact", json!(true)),
            ("positive_score_impact", json!("false")),
            ("positive_score_impact", json!("no")),
            ("positive_score_impact", json!(null)),
            ("meta", json!({"unit": "clicks"})),
            ("copy_to", json!("g")),
            ("index", json!(false)),
            ("store", json!(true)),
            ("doc_values", json!(true)),
            ("boost", json!(2)),
            ("similarity", json!("BM25")),
            ("fields", json!({"k": {"type": "keyword"}})),
            ("null_value", json!(1)),
            ("ignore_malformed", json!(true)),
            ("ignore_above", json!(3)),
            ("coerce", json!(true)),
            ("bogus", json!(1)),
        ] {
            let name = unique_name("rank-features");
            let field = json!({"type": kind, param: value});
            let body = json!({"mappings": {"properties": {"f": field}}}).to_string();
            let created = call("PUT", &format!("/{name}"), Some(&body)).await;
            let answer = if created.0 == StatusCode::OK {
                let shown = ok("GET", &format!("/{name}/_mapping"), None).await;
                shown[&name]["mappings"]["properties"]["f"].clone()
            } else {
                refusal(&created.1)
            };
            delete_index_quietly(&name).await;
            said.push(json!([field, answer]));
        }
    }
    assert_json_snapshot!(said);
}

#[tokio::test]
async fn documents_that_do_not_fit() {
    let name = index().await;
    let mut said = Vec::new();
    for document in [
        json!({"f": -1}),
        json!({"f": 0}),
        json!({"f": 1e39}),
        json!({"f": "1e39"}),
        json!({"f": "NaN"}),
        json!({"f": "1e-40"}),
        json!({"f": "x"}),
        json!({"f": ""}),
        json!({"f": true}),
        json!({"f": {"a": 1}}),
        json!({"f": [1, 2]}),
        json!({"f": []}),
        json!({"less": 0}),
        json!({"less": "1e38"}),
        json!({"s": 1}),
        json!({"s": null}),
        json!({"s": "a"}),
        json!({"s": []}),
        json!({"s": {"a": -1}}),
        json!({"s": {"a": 0}}),
        json!({"s": {"a": "x"}}),
        json!({"s": {"a": true}}),
        json!({"s": {"a": [1]}}),
        json!({"s": {"a": {"b": 1}}}),
        json!({"s": [{"a": 1}, {"a": 2}]}),
        json!({"s.a": 4}),
        json!({"k": "b"}),
        json!({"copied": 1, "n": 2}),
        json!({"o": [{"f": 1}, {"f": 2}]}),
        json!({"x": {"f": [1, 2]}}),
    ] {
        let path = format!("/{name}/_doc/9");
        let answer = call("PUT", &path, Some(&document.to_string())).await;
        let result = if answer.0.is_success() {
            "fits".into()
        } else {
            refusal(&answer.1)
        };
        said.push(json!([document, result]));
    }
    assert_json_snapshot!(said);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn functions() {
    let name = index().await;
    let asked = [
        ("f", json!({})),
        ("less", json!({})),
        ("s.a", json!({})),
        ("fewer.a", json!({})),
        ("k.r", json!({})),
        ("o.f", json!({})),
        ("copied", json!({})),
        ("s.c.d", json!({})),
        ("s.none", json!({})),
        ("none", json!({})),
        ("o", json!({})),
        ("f*", json!({})),
        ("k", json!({})),
        ("s", json!({})),
        ("t", json!({})),
        ("f", json!({"saturation": {}})),
        ("f", json!({"saturation": {"pivot": 8}})),
        ("f", json!({"saturation": {"pivot": "4"}})),
        ("f", json!({"saturation": {"pivot": 0}})),
        ("f", json!({"log": {"scaling_factor": 2}})),
        ("f", json!({"log": {"scaling_factor": 1}})),
        ("f", json!({"log": {"scaling_factor": 0.5}})),
        ("less", json!({"log": {"scaling_factor": 2}})),
        ("fewer.a", json!({"log": {"scaling_factor": 2}})),
        ("f", json!({"sigmoid": {"pivot": 7, "exponent": 0.6}})),
        ("less", json!({"sigmoid": {"pivot": 0.5, "exponent": 2}})),
        ("f", json!({"sigmoid": {"pivot": 0, "exponent": 1}})),
        ("f", json!({"sigmoid": {"pivot": 1, "exponent": 0}})),
        ("f", json!({"linear": {}})),
        ("less", json!({"linear": {}})),
        ("s.a", json!({"linear": {}})),
        ("f", json!({"boost": 3})),
        ("f", json!({"boost": 0})),
        ("none", json!({"log": {"scaling_factor": 0}})),
    ];
    let asked = asked.iter().map(|(field, more)| ranked(field, more));
    let said = queries(&name, asked.collect()).await;
    assert_json_snapshot!(said);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn bad_queries() {
    let name = index().await;
    let mut asked: Vec<Value> = [
        json!({"saturation": null}),
        json!({"saturation": {"pivot": null}}),
        json!({"saturation": {"pivot": "x"}}),
        json!({"saturation": {"x": 1}}),
        json!({"log": 3}),
        json!({"log": {}}),
        json!({"sigmoid": {}}),
        json!({"sigmoid": {"pivot": 7}}),
        json!({"sigmoid": {"exponent": 7}}),
        json!({"linear": {"a": 1}}),
        json!({"linear": {}, "log": {"scaling_factor": 2}}),
        json!({"boost": "x"}),
        json!({"boost": true}),
        json!({"_name": 5}),
        json!({"bogus": 1}),
        json!({"field": 5}),
        json!({"field": null}),
        json!({"field": ["f"]}),
    ]
    .iter()
    .map(|more| ranked("f", more))
    .collect();
    asked.extend([json!({}), json!([]), json!("f")].map(|query| json!({ "rank_feature": query })));
    let said = queries(&name, asked).await;
    assert_json_snapshot!(said);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn beside_other_queries() {
    let name = index().await;
    let f = ranked("f", &json!({}));
    let nested = json!({"nested": {"path": "x", "query": ranked("x.f", &json!({}))}});
    let summed = json!({"nested": {
        "path": "x", "score_mode": "sum", "query": ranked("x.f", &json!({"linear": {}})),
    }});
    let said = queries(
        &name,
        vec![
            json!({"bool": {"must": {"match": {"t": "one"}}, "should": [f, ranked("s.a", &json!({"boost": 2}))]}}),
            json!({"bool": {"filter": f}}),
            json!({"bool": {"must_not": f}}),
            json!({"constant_score": {"filter": f}}),
            json!({"boosting": {"positive": f, "negative": ranked("s.a", &json!({})), "negative_boost": 0.5}}),
            json!({"dis_max": {"queries": [f, ranked("less", &json!({}))]}}),
            json!({"function_score": {"query": f, "weight": 2}}),
            nested.clone(),
            summed,
            // The mean is that of every object in the shard.
            json!({"bool": {"filter": {"term": {"k": "7"}}, "must": nested}}),
        ],
    )
    .await;
    assert_json_snapshot!(said);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn other_uses() {
    let name = index().await;
    let mut bodies = vec![
        json!({"query": {"exists": {"field": "f"}}}),
        json!({"query": {"exists": {"field": "s"}}}),
        json!({"query": {"exists": {"field": "s.a"}}}),
        json!({"query": {"exists": {"field": "o"}}}),
        json!({"query": {"query_string": {"query": "5"}}}),
        json!({"query": {"query_string": {"query": "f:3"}}}),
        json!({"query": {"multi_match": {"query": "3", "fields": ["f", "k"]}}}),
    ];
    for field in ["f", "s", "s.a"] {
        for (query, value) in [
            ("term", json!(3)),
            ("terms", json!([3])),
            ("match", json!(3)),
            ("match_phrase", json!("3")),
            ("match_bool_prefix", json!("3")),
            ("match_phrase_prefix", json!("3")),
            ("range", json!({"gte": 1})),
            ("prefix", json!("3")),
            ("wildcard", json!("3*")),
            ("regexp", json!("3")),
            ("fuzzy", json!("3")),
        ] {
            bodies.push(json!({"query": {query: {field: value}}}));
        }
    }
    for field in ["f", "s"] {
        bodies.extend([
            json!({"sort": [field]}),
            json!({"collapse": {"field": field}}),
            json!({"aggs": {"x": {"avg": {"field": field}}}}),
            json!({"aggs": {"x": {"terms": {"field": field}}}}),
            json!({"docvalue_fields": [field]}),
            json!({"fields": [field]}),
            json!({"fields": [{"field": field, "format": "x"}]}),
            json!({"query": {"function_score": {"field_value_factor": {"field": field}}}}),
        ]);
    }
    let said = answers(&name, bodies).await;
    assert_json_snapshot!(said);
    let caps = ok("GET", &format!("/{name}/_field_caps?fields=f,s,s.a"), None).await;
    assert_json_snapshot!("field_caps", caps["fields"]);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn explained() {
    let name = index().await;
    let mut said = Vec::new();
    for query in [
        ranked("f", &json!({})),
        ranked("f", &json!({"boost": 3, "log": {"scaling_factor": 2}})),
        ranked("less", &json!({"sigmoid": {"pivot": 7, "exponent": 0.6}})),
        ranked("s.a", &json!({"boost": 2, "linear": {}})),
    ] {
        let body = json!({ "query": query }).to_string();
        let answer = ok("GET", &format!("/{name}/_explain/0"), Some(&body)).await;
        // The index has a `nested` field, so that OpenSearch wraps the query in one more.
        let explained = &answer["explanation"];
        let explained = match explained["description"].as_str() {
            Some("sum of:") => &explained["details"][0],
            _ => explained,
        };
        said.push(json!([query, explained]));
    }
    assert_json_snapshot!(said);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn updates_of_the_mapping() {
    let name = index().await;
    let mut said = Vec::new();
    for fields in [
        json!({"f": {"type": "rank_feature", "positive_score_impact": false}}),
        json!({"less": {"type": "rank_feature"}}),
        json!({"s": {"type": "rank_features", "positive_score_impact": false}}),
        json!({"f": {"type": "float"}}),
        json!({"s": {"type": "rank_feature"}}),
        json!({"s": {"properties": {"a": {"type": "long"}}}}),
        json!({"f": {"type": "rank_feature", "meta": {"unit": "clicks"}}}),
        json!({"new": {"type": "rank_features"}}),
    ] {
        let body = json!({ "properties": fields }).to_string();
        let answer = call("PUT", &format!("/{name}/_mapping"), Some(&body)).await;
        said.push(json!([fields, shown(answer, "/acknowledged")]));
    }
    assert_json_snapshot!(said);
    delete_index_quietly(&name).await;
}
