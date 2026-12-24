//! The `span_*` queries as OpenSearch 3.10.1 answers them (ADR 0246).
//! <https://docs.opensearch.org/3.10/query-dsl/span/index/>

use insta::{assert_json_snapshot, with_settings};
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, put_index, unique_name},
    intervals::{found, texts},
};

mod refused;

fn term(word: &str) -> Value {
    term_in("t", word)
}

fn term_in(field: &str, word: &str) -> Value {
    json!({"span_term": {field: word}})
}

fn near(clauses: &[Value], slop: i32, in_order: bool) -> Value {
    json!({"span_near": {"clauses": clauses, "slop": slop, "in_order": in_order}})
}

fn gap(width: i32) -> Value {
    json!({"span_gap": {"t": width}})
}

fn one_of(clauses: &[Value]) -> Value {
    json!({"span_or": {"clauses": clauses}})
}

fn like(query: &Value) -> Value {
    json!({"span_multi": {"match": query}})
}

fn masked(query: &Value) -> Value {
    json!({"field_masking_span": {"query": query, "field": "t"}})
}

/// `query` with the parameters of `more`, whatever its name is.
fn with(mut query: Value, more: &Value) -> Value {
    let body = query.as_object_mut().unwrap().values_mut().next().unwrap();
    for (name, value) in more.as_object().unwrap() {
        body[name] = value.clone();
    }
    query
}

/// What each of `queries` finds, by the text of the query.
async fn compared(queries: impl IntoIterator<Item = Value>) -> Map<String, Value> {
    let name = texts().await;
    let mut all = Map::new();
    for query in queries {
        let shown = query.to_string().replace('"', "");
        all.insert(shown, found(&name, &query).await);
    }
    delete_index_quietly(&name).await;
    all
}

#[tokio::test]
async fn words() {
    let fuzzy = json!({"value": "fod", "fuzziness": 2, "max_expansions": 1});
    let queries = [
        term("quick"),
        term("Quick"),
        term_in("missing", "quick"),
        term_in("k", "cold"),
        json!({"span_term": {"t": {"value": "quick", "boost": 2, "_name": "x"}}}),
        json!({"span_term": {"t": {"term": "quick"}}}),
        like(&json!({"prefix": {"t": "qu"}})),
        like(&json!({"prefix": {"t": {"value": "qu", "boost": 3}}})),
        like(&json!({"prefix": {"t": {"value": "QU", "case_insensitive": true}}})),
        like(&json!({"prefix": {"prefixed": "qu"}})),
        like(&json!({"prefix": {"prefixed": "q"}})),
        like(&json!({"prefix": {"missing": "q"}})),
        like(&json!({"wildcard": {"t": "*o*"}})),
        like(&json!({"wildcard": {"t": {"value": "F?X", "case_insensitive": true}}})),
        like(&json!({"regexp": {"t": "f.*"}})),
        like(&json!({"fuzzy": {"t": "colt"}})),
        like(&json!({"fuzzy": {"t": fuzzy}})),
        like(&json!({"range": {"t": {"gte": "c", "lt": "f"}}})),
        with(like(&json!({"prefix": {"t": "qu"}})), &json!({"boost": 2})),
    ];
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn words_near_each_other() {
    let (quick, brown, fox) = (term("quick"), term("brown"), term("fox"));
    let two = [quick.clone(), fox.clone()];
    let phrase = near(&[quick.clone(), brown.clone()], 0, true);
    let queries = [
        json!({"span_near": {"clauses": [quick, brown]}}),
        json!({"span_near": {"clauses": [quick, brown], "slop": "1", "in_order": "false"}}),
        near(std::slice::from_ref(&quick), 0, true),
        near(&two, 1, true),
        near(&two, 1, false),
        near(&two, 9, true),
        near(&two, -1, true),
        near(&[quick.clone(), quick.clone()], 0, true),
        near(&[quick.clone(), quick.clone()], 0, false),
        near(&[quick.clone(), term("zzz")], 9, true),
        near(&[quick.clone(), gap(1), fox.clone()], 0, true),
        near(&[quick.clone(), gap(1), fox.clone()], 2, true),
        near(&[quick.clone(), gap(0), brown.clone()], 0, true),
        near(&[gap(2), fox.clone()], 0, true),
        near(&[quick.clone(), gap(1)], 0, true),
        near(&[near(&two, 1, true), term("dog")], 6, true),
        near(&[one_of(&[quick.clone(), phrase]), fox.clone()], 0, true),
        with(near(&two, 1, true), &json!({"boost": 3})),
    ];
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn combinations() {
    let (quick, brown, fox) = (term("quick"), term("brown"), term("fox"));
    let wide = near(&[quick.clone(), term("dog")], 9, true);
    let not = |more: &Value| {
        let both = json!({"span_not": {"include": quick, "exclude": brown}});
        with(both, more)
    };
    let two =
        |name: &str, big: &Value, little: &Value| json!({name: {"big": big, "little": little}});
    let other = term_in("stopped", "fox");
    let queries = [
        one_of(&[quick.clone(), term("cold")]),
        one_of(&[quick.clone(), quick.clone()]),
        not(&json!({})),
        not(&json!({"post": 1})),
        not(&json!({"pre": 1})),
        not(&json!({"dist": 1})),
        not(&json!({"post": -3})),
        json!({"span_first": {"match": quick, "end": 1}}),
        json!({"span_first": {"match": quick, "end": "2", "boost": 2}}),
        two("span_containing", &wide, &fox),
        two("span_containing", &fox, &wide),
        two("span_within", &wide, &fox),
        two("span_within", &fox, &fox),
        masked(&other),
        json!({"span_field_masking": {"query": fox, "field": "missing"}}),
        near(&[quick.clone(), masked(&other)], 3, true),
        near(&[masked(&other), quick.clone()], 3, false),
    ];
    assert_json_snapshot!(compared(queries).await);
}

/// The query as Lucene shows it, and the words that it marks.
#[tokio::test]
async fn shown() {
    let (quick, fox) = (term("quick"), term("fox"));
    let two = [quick.clone(), fox.clone()];
    let queries = [
        quick.clone(),
        near(&two, 1, true),
        near(std::slice::from_ref(&quick), 0, true),
        near(&[gap(1)], 0, true),
        near(&[quick.clone(), gap(1), fox.clone()], 0, true),
        with(near(&two, 3, false), &json!({"boost": 2})),
        one_of(&[quick.clone(), near(&[term("brown"), fox.clone()], 0, true)]),
        json!({"span_not": {"include": quick, "exclude": term("the"), "pre": 1}}),
        json!({"span_first": {"match": quick, "end": 1}}),
        json!({"span_containing": {"big": near(&[quick.clone(), term("dog")], 9, true), "little": fox}}),
        json!({"span_within": {"big": near(&[quick.clone(), term("dog")], 9, true), "little": fox}}),
        like(&json!({"wildcard": {"t": "*o*"}})),
        like(&json!({"fuzzy": {"t": "colt"}})),
        like(&json!({"range": {"t": {"gte": "c", "lt": "f"}}})),
        like(&json!({"prefix": {"prefixed": "qu"}})),
        like(&json!({"prefix": {"missing": "qu"}})),
        near(
            &[quick.clone(), masked(&term_in("stopped", "fox"))],
            3,
            true,
        ),
    ];
    let name = texts().await;
    let mut all = Map::new();
    for query in queries {
        let highlight = json!({"fields": {"t": {}, "stopped": {}, "prefixed": {}}});
        let body = json!({"query": query, "_source": false, "sort": ["n"], "highlight": highlight});
        let path = format!("/{name}/_search");
        let answer = ok("POST", &path, Some(&body.to_string())).await;
        let hits = answer["hits"]["hits"].as_array().unwrap().iter();
        let marked: Vec<&Value> = hits.map(|hit| &hit["highlight"]).collect();
        let path = format!("/{name}/_validate/query?explain=true");
        let answer = ok("POST", &path, Some(&json!({ "query": query }).to_string())).await;
        let explained = answer["explanations"][0]["explanation"].as_str().unwrap();
        // OpenSearch adds a clause that keeps the documents of nested objects out.
        let explained = explained.split(" #").next().unwrap();
        all.insert(
            query.to_string().replace('"', ""),
            json!([explained.trim_start_matches('+'), marked]),
        );
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}

/// The score of a document, explained.
#[rstest]
#[case::matching("fox quick", true)]
#[case::other("quick", false)]
#[tokio::test]
async fn explained(#[case] text: &str, #[case] matches: bool) {
    let name = unique_name("spans-explained");
    put_index(&name, Some(&json!({"settings": {"number_of_shards": 1}}))).await;
    let lines = format!(
        "{{\"index\": {{\"_id\": \"1\"}}}}\n{}\n",
        json!({"t": text})
    );
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    let queries = [
        term("quick"),
        near(&[term("quick"), term("fox")], 1, false),
        json!({"span_first": {"match": like(&json!({"prefix": {"t": "f"}})), "end": 1}}),
    ];
    let mut all = Vec::new();
    for query in queries {
        let path = format!("/{name}/_explain/1");
        let answer = ok("POST", &path, Some(&json!({ "query": query }).to_string())).await;
        all.push(answer["explanation"].clone());
    }
    delete_index_quietly(&name).await;
    with_settings!({snapshot_suffix => matches.to_string()}, { assert_json_snapshot!(all); });
}

/// In a `nested` query, a `bool`, and a `constant_score`.
#[tokio::test]
async fn inside_other_queries() {
    let phrase = |field: &str| {
        near(
            &[term_in(field, "cold"), term_in(field, "porridge")],
            0,
            true,
        )
    };
    let queries = [
        json!({"nested": {"path": "o", "query": phrase("o.t")}}),
        json!({"bool": {"must": [phrase("t")], "must_not": [term("food")]}}),
        json!({"bool": {"filter": [phrase("t")], "should": [phrase("t"), {"term": {"n": 1}}]}}),
        json!({"constant_score": {"filter": phrase("t")}}),
    ];
    assert_json_snapshot!(compared(queries).await);
}
