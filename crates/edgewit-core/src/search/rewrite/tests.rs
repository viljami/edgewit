//! Scores are those OpenSearch 3.10.1 gives (`tests/found.json`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::Method;
use crate::search::{
    limits::max_clauses,
    tests::recorded::{Recorded, Texts},
};

fn recorded() -> Recorded<Value> {
    serde_json::from_str(include_str!("tests/found.json")).unwrap()
}

#[fixture]
fn texts() -> Texts {
    let properties = json!({
        "t": {"type": "text"}, "u": {"type": "text"}, "k": {"type": "keyword"},
        "kn": {"type": "keyword", "index": false}, "w": {"type": "wildcard"}, "m": {"type": "match_only_text"},
        "nn": {"type": "text", "norms": false}, "b": {"type": "text", "similarity": "boolean"},
        "p": {"type": "text", "index_prefixes": {}}, "s": {"type": "search_as_you_type"},
        "z": {"type": "keyword", "normalizer": "lowercase"}, "c": {"type": "constant_keyword", "value": "dog"},
        "n": {"type": "long"},
    });
    let texts = Texts::new(&json!({"mappings": {"properties": properties}}), &[], &[]);
    for (id, document) in recorded().texts.iter().enumerate() {
        texts.write(&id.to_string(), document);
    }
    texts
}

#[rstest]
fn terms_score_as_in_opensearch(texts: Texts) {
    for answer in recorded().answers {
        let query = answer.query.clone();
        assert_eq!(texts.found(&query), answer.rounded(), "{query}");
    }
}

#[rstest]
#[case::constant("constant_score", Method::Constant)]
#[case::blended("constant_score_blended", Method::ConstantBlended)]
#[case::boolean("constant_score_boolean", Method::ConstantBoolean)]
#[case::scoring("scoring_boolean", Method::Boolean)]
#[case::top("top_terms_7", Method::Top(7))]
#[case::none_of_them("top_terms_0", Method::Top(0))]
#[case::zeros("top_terms_010", Method::Top(10))]
#[case::boosts("top_terms_boost_12", Method::TopBoost(12))]
#[case::frequencies("top_terms_blended_freqs_3", Method::TopBlended(3))]
fn a_method(#[case] name: &str, #[case] method: Method) {
    assert_eq!(Method::parse(name), Ok(method));
}

#[rstest]
#[case::unknown("x", "Failed to parse rewrite_method [x]")]
#[case::empty("", "Failed to parse rewrite_method []")]
#[case::upper_case("SCORING_BOOLEAN", "Failed to parse rewrite_method [SCORING_BOOLEAN]")]
#[case::no_number("top_terms_", "Failed to parse rewrite_method [top_terms_]")]
#[case::below_zero("top_terms_-1", "Failed to parse rewrite_method [top_terms_-1]")]
#[case::a_number("1", "Failed to parse rewrite_method [1]")]
#[case::a_fraction("top_terms_1.5", "For input string: \"1.5\"")]
#[case::too_large("top_terms_boost_99999999999", "For input string: \"99999999999\"")]
fn no_method(#[case] name: &str, #[case] reason: &str) {
    assert_eq!(Method::parse(name), Err(reason.to_owned()));
}

#[rstest]
#[case::prefix(json!({"prefix": {"t": {"value": "do", "rewrite": "x"}}}))]
#[case::another_type(json!({"prefix": {"n": {"value": "do", "rewrite": "x"}}}))]
#[case::fuzzy(json!({"fuzzy": {"t": {"value": "do", "rewrite": "x"}}}))]
#[case::metadata(json!({"fuzzy": {"_id": {"value": "do", "rewrite": "x"}}}))]
#[case::span_multi(json!({"span_multi": {"match": {"prefix": {"t": {"value": "do", "rewrite": "x"}}}}}))]
#[case::unused(json!({"match": {"none": {"query": "do", "fuzzy_rewrite": "x"}}}))]
#[case::the_last_word(json!({"match_bool_prefix": {"t": {"query": "do", "fuzziness": 1, "fuzzy_rewrite": "x"}}}))]
#[case::several_fields(json!({"multi_match": {"query": "do", "fields": ["t"], "fuzzy_rewrite": "x"}}))]
#[case::patterns(json!({"query_string": {"query": "do", "rewrite": "x"}}))]
#[case::fuzzy_terms(json!({"query_string": {"query": "do", "fuzzy_rewrite": "x"}}))]
fn a_shard_refuses_no_method(texts: Texts, #[case] query: Value) {
    let reason = "! failed to create query: Failed to parse rewrite_method [x]";
    assert_eq!(texts.found(&query), reason);
}

#[rstest]
#[case::prefix(json!({"prefix": {"none": {"value": "do", "rewrite": "x"}}}))]
#[case::fuzzy(json!({"fuzzy": {"none": {"value": "do", "rewrite": "x"}}}))]
#[case::span_multi(json!({"span_multi": {"match": {"prefix": {"none": {"value": "do", "rewrite": "x"}}}}}))]
#[case::no_terms(json!({"prefix": {"t": {"value": "do", "rewrite": "top_terms_0"}}}))]
fn finds_nothing(texts: Texts, #[case] query: Value) {
    assert_eq!(texts.found(&query), "");
}

/// One text with as many words that start with `do` as `count`.
fn many(count: usize) -> Texts {
    let words: Vec<String> = (0..count).map(|n| format!("do{n:04}")).collect();
    let body =
        json!({"mappings": {"properties": {"t": {"type": "text"}, "k": {"type": "keyword"}}}});
    let texts = Texts::new(&body, &[], &[]);
    texts.write("0", &json!({"t": words.join(" "), "k": words}));
    texts
}

#[rstest]
fn a_term_is_a_clause(#[values("t", "k")] field: &str) {
    let (enough, too_many) = (many(max_clauses()), many(max_clauses() + 1));
    let with = |method| json!({"prefix": {field: {"value": "do", "rewrite": method}}});
    for method in ["constant_score_boolean", "scoring_boolean"] {
        let query = with(method);
        assert!(enough.found(&query).starts_with("0:"), "{method}");
        let reason = "! maxClauseCount is set to 1024";
        assert_eq!(too_many.found(&query), reason, "{method}");
    }
    for method in ["constant_score", "top_terms_5000", "top_terms_boost_1025"] {
        assert!(too_many.found(&with(method)).starts_with("0:"), "{method}");
    }
    let most = json!({"prefix": {field: {"value": "do", "rewrite": "top_terms_boost_5000"}}});
    assert_eq!(too_many.found(&most), "0:1024.00000");
}

const NESTED: &str = "! Query contains too many nested clauses; maxClauseCount is set to 1024";

#[rstest]
#[case::in_one_bool("scoring_boolean", 1, "! maxClauseCount is set to 1024")]
#[case::best("top_terms_boost_5000", 1, "! maxClauseCount is set to 1024")]
#[case::one_more("constant_score_boolean", 1, "0:1.00000")]
#[case::two_more("constant_score_boolean", 2, NESTED)]
#[case::constant("constant_score", 2, "0:1.00000")]
fn clauses_count_together(
    #[values("t", "k")] field: &str,
    #[case] method: &str,
    #[case] others: usize,
    #[case] expected: &str,
) {
    let mut should = vec![json!({"prefix": {field: {"value": "do", "rewrite": method}}})];
    should.extend((0..others).map(|other| json!({"term": {field: other.to_string()}})));
    let query = json!({"bool": {"should": should}});
    assert_eq!(many(max_clauses()).found(&query), expected);
}

#[rstest]
#[case::one(1, "0:1024.00000")]
#[case::two(2, NESTED)]
fn clauses_of_a_dis_max(#[case] others: usize, #[case] expected: &str) {
    let mut queries =
        vec![json!({"prefix": {"t": {"value": "do", "rewrite": "top_terms_boost_5000"}}})];
    queries.extend((0..others).map(|other| json!({"term": {"t": other.to_string()}})));
    let query = json!({"dis_max": {"queries": queries}});
    assert_eq!(many(max_clauses()).found(&query), expected);
}
