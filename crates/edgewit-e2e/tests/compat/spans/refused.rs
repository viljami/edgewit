//! What the `span_*` queries refuse.

use insta::assert_json_snapshot;
use serde_json::json;

use super::*;

#[tokio::test]
async fn refused_parameters() {
    let a = term("a");
    let queries = [
        json!({"span_term": {"t": null}}),
        json!({"span_term": {}}),
        json!({"span_term": {"t": {}}}),
        json!({"span_term": {"t": "a", "u": "b"}}),
        json!({"span_term": {"t": {"value": "a", "x": 1}}}),
        json!({"span_term": "a"}),
        json!({"span_near": {}}),
        json!({"span_near": {"clauses": []}}),
        json!({"span_near": {"clauses": {}}}),
        json!({"span_near": {"clauses": [{}]}}),
        json!({"span_near": {"clauses": ["a"]}}),
        json!({"span_near": {"clauses": [{"match": {"t": "a"}}]}}),
        json!({"span_near": {"clauses": [a], "slop": null}}),
        json!({"span_near": {"clauses": [a], "slop": "x"}}),
        json!({"span_near": {"clauses": [a], "in_order": "x"}}),
        json!({"span_near": {"clauses": [a], "collect_payloads": true}}),
        json!({"span_near": {"clauses": [a, {"span_gap": {}}]}}),
        json!({"span_near": {"clauses": [a, {"span_gap": {"t": 1, "u": 2}}]}}),
        json!({"span_or": {}}),
        json!({"span_or": {"clauses": [{"match_all": {}}]}}),
        json!({"span_or": {"clauses": [a], "slop": 1}}),
        json!({"span_not": {"include": a}}),
        json!({"span_not": {"exclude": a}}),
        json!({"span_not": {"include": {"match_all": {}}, "exclude": a}}),
        json!({"span_not": {"include": a, "exclude": a, "dist": 1, "pre": 1}}),
        json!({"span_not": {"include": a, "exclude": a, "x": {}}}),
        json!({"span_first": {"match": a}}),
        json!({"span_first": {"end": 1}}),
        json!({"span_first": {"match": a, "end": -1}}),
        json!({"span_multi": {}}),
        json!({"span_multi": {"match": {"term": {"t": "a"}}}}),
        json!({"span_multi": {"match": a}}),
        json!({"span_multi": {"match": {"prefix": {"t": "a"}}, "x": 1}}),
        json!({"span_containing": {"big": a}}),
        json!({"span_containing": {"little": a}}),
        json!({"span_containing": {"big": {"match_all": {}}, "little": a}}),
        json!({"span_within": {"big": a}}),
        json!({"span_within": {"little": a}}),
        json!({"span_within": {"big": a, "little": {"match_all": {}}}}),
        json!({"field_masking_span": {}}),
        json!({"field_masking_span": {"query": a}}),
        json!({"field_masking_span": {"query": {"match_all": {}}, "field": "t"}}),
        json!({"field_masking_span": {"query": a, "field": "t", "x": 1}}),
    ];
    assert_json_snapshot!(compared(queries).await);
}

/// Only the outermost query may have a boost.
#[tokio::test]
async fn a_boost_within() {
    let boosted = json!({"span_term": {"t": {"value": "a", "boost": 2}}});
    let a = term("a");
    let queries = [
        json!({"span_near": {"clauses": [boosted]}}),
        json!({"span_or": {"clauses": [boosted]}}),
        json!({"span_not": {"include": boosted, "exclude": a}}),
        json!({"span_not": {"include": a, "exclude": boosted}}),
        json!({"span_first": {"match": boosted, "end": 1}}),
        json!({"span_containing": {"big": boosted, "little": a}}),
        json!({"span_within": {"big": a, "little": boosted}}),
        json!({"field_masking_span": {"query": boosted, "field": "t"}}),
    ];
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn fields_that_cannot_answer() {
    let (quick, other) = (term("quick"), term_in("stopped", "fox"));
    let queries = [
        term_in("k", "porridge"),
        term_in("m", "cold"),
        term_in("freqs", "cold"),
        term_in("off", "cold"),
        near(&[quick.clone(), other.clone()], 9, true),
        near(
            &[quick.clone(), json!({"span_gap": {"stopped": 1}})],
            9,
            true,
        ),
        near(&[quick.clone(), gap(1), term("fox")], 9, false),
        one_of(&[quick.clone(), other.clone()]),
        json!({"span_not": {"include": quick, "exclude": other}}),
        json!({"span_containing": {"big": quick, "little": other}}),
        json!({"span_within": {"big": quick, "little": other}}),
        like(&json!({"prefix": {"k": "a"}})),
        like(&json!({"prefix": {"n": "1"}})),
        like(&json!({"fuzzy": {"n": 1}})),
        like(&json!({"range": {"n": {"gte": 1}}})),
        like(&json!({"range": {"k": {"gte": "a"}}})),
        near(
            &[like(&json!({"prefix": {"missing": "a"}})), quick],
            9,
            true,
        ),
    ];
    assert_json_snapshot!(compared(queries).await);
}
