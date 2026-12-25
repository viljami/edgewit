//! Scores are those OpenSearch 3.10.1 gives (`tests/found.json`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::Method;
use crate::{
    json_tree,
    search::{
        limits::max_clauses,
        query,
        tests::recorded::{Recorded, Texts},
    },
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
    let properties = json!({
        "t": {"type": "text"}, "k": {"type": "keyword"}, "p": {"type": "text", "index_prefixes": {}},
    });
    let body = json!({"mappings": {"properties": properties}});
    let texts = Texts::new(&body, &[], &[]);
    texts.write(
        "0",
        &json!({"t": words.join(" "), "p": words.join(" "), "k": words}),
    );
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

/// `index_prefixes` keeps the starts of two to five letters.
#[rstest]
#[case::kept("do", 1)]
#[case::one_letter_short("d", 1)]
#[case::longer_than_kept("do0000", 1)]
fn a_start_that_is_kept_is_one_clause(#[case] start: &str, #[case] others: usize) {
    let mut should = vec![json!({"prefix": {"p": {"value": start, "rewrite": "scoring_boolean"}}})];
    should.extend((0..others).map(|other| json!({"term": {"p": other.to_string()}})));
    let found = many(max_clauses()).found(&json!({"bool": {"should": should}}));
    assert!(found.starts_with("0:"), "{found}");
}

#[rstest]
fn a_scored_pattern_scores_nested_objects(#[values("prefix", "wildcard")] kind: &str) {
    let words = json!({"type": "nested", "properties": {"t": {"type": "text"}}});
    let body = json!({"mappings": {"properties": {"o": words}}});
    let texts = Texts::new(&body, &[], &[]);
    texts.write("0", &json!({"o": [{"t": "dog"}, {"t": "a dog and a cat"}]}));
    texts.write("1", &json!({"o": [{"t": "cat"}]}));
    let pattern = if kind == "prefix" { "do" } else { "do*" };
    let nested = |query: Value| texts.found(&json!({"nested": {"path": "o", "query": query}}));
    let scored = nested(json!({kind: {"o.t": {"value": pattern, "rewrite": "scoring_boolean"}}}));
    assert_eq!(scored, nested(json!({"term": {"o.t": "dog"}})));
}

#[rstest]
#[case::leading(false, "*og", "! Failed to parse query [*og]")]
#[case::allowed(true, "*og", "1:1.00000")]
#[case::not_leading(false, "d*g", "1:1.00000")]
fn a_leading_wildcard_may_be_refused(
    #[case] allowed: bool,
    #[case] pattern: &str,
    #[case] expected: &str,
) {
    let body = json!({"mappings": {"properties": {"t": {"type": "text"}}}});
    let texts = Texts::new(&body, &[], &[]);
    texts.write("1", &json!({"t": "dog"}));
    let query = json!({"query": pattern, "fields": ["t"], "allow_leading_wildcard": allowed});
    assert_eq!(texts.found(&json!({ "query_string": query })), expected);
}

#[rstest]
#[case::value(json!({"value": null}), "[fuzzy] unexpected token [VALUE_NULL] after [value]")]
#[case::method(json!({"value": "x", "rewrite": null}), "[fuzzy] unexpected token [VALUE_NULL] after [rewrite]")]
fn fuzzy_takes_no_null(#[case] body: Value, #[case] reason: &str) {
    let node = json_tree::parse(&json!({"fuzzy": {"t": body}}).to_string()).unwrap();
    assert_eq!(query::parse(&node).unwrap_err().reason, reason);
}
