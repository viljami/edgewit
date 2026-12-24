//! What the `span_*` queries find and refuse: `tests/found.json` has queries made by hand and at random, with the
//! scores and the text that OpenSearch 3.10.1 gave for each, and `tests/refused.json` what it refuses. More are in the
//! compat tests (`spans.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::search::tests::recorded::{Recorded, Texts, check_refused};

fn recorded() -> Recorded {
    serde_json::from_str(include_str!("tests/found.json")).unwrap()
}

#[fixture]
fn texts() -> Texts {
    let stopped = json!({"tokenizer": "standard", "filter": ["st"]});
    let analysis = json!({
        "filter": {"st": {"type": "stop", "stopwords": ["d"]}}, "analyzer": {"s": stopped},
        "normalizer": {"low": {"type": "custom", "filter": ["lowercase"]}},
    });
    let properties = json!({
        "t": {"type": "text"}, "u": {"type": "text", "analyzer": "s"},
        "p": {"type": "text", "index_prefixes": {}}, "n": {"type": "text", "norms": false},
        "k": {"type": "keyword", "normalizer": "low"}, "f": {"type": "text", "index_options": "freqs"},
        "m": {"type": "match_only_text"}, "off": {"type": "text", "index": false},
        "w": {"type": "wildcard"}, "b": {"type": "boolean"}, "al": {"type": "alias", "path": "t"},
        "o": {"type": "nested", "properties": {"x": {"type": "text"}}},
    });
    let body = json!({"settings": {"analysis": analysis}, "mappings": {"properties": properties}});
    let fields = ["t", "u", "p", "n", "k", "f", "m", "off", "w"];
    Texts::new(&body, &recorded().texts, &fields)
}

fn term(field: &str, word: &str) -> Value {
    json!({"span_term": {field: word}})
}

fn near(clauses: &[Value], slop: i32) -> Value {
    json!({"span_near": {"clauses": clauses, "slop": slop}})
}

#[rstest]
fn queries_find_what_opensearch_finds(texts: Texts) {
    for answer in recorded().answers {
        let query = answer.query.clone();
        assert_eq!(texts.found(&query), answer.rounded(), "{query}");
        if let Some(shown) = answer.shown {
            assert_eq!(texts.shown(&query), shown, "{query}");
        }
    }
}

#[test]
fn queries_are_refused_as_in_opensearch() {
    check_refused(include_str!("tests/refused.json"), str::to_owned);
}

/// Only when the word is there, as in OpenSearch.
#[rstest]
#[case::keyword("k")]
#[case::frequencies("f")]
#[case::text_to_match_only("m")]
fn words_without_positions(texts: Texts, #[case] field: &str) {
    let text = recorded().texts[1].clone();
    let word = if field == "k" { text } else { "a".to_owned() };
    let refused = format!(
        "! field \"{field}\" was indexed without position data; cannot run SpanTermQuery (term={word})"
    );
    let like = json!({"span_multi": {"match": {"wildcard": {field: format!("{word}*")}}}});

    assert_eq!(
        texts.found(&term(field, &word.to_uppercase())),
        if field == "k" { &refused } else { "" }
    );
    assert_eq!(texts.found(&term(field, &word)), refused);
    assert_eq!(texts.found(&like), refused);
    assert_eq!(texts.found(&term(field, "zzz")), "");
}

#[rstest]
#[case::not_indexed(
    term("off", "a"),
    "Cannot search on field [off] since it is not indexed."
)]
#[case::flag(
    term("b", "true"),
    "Cannot extract a term from a query on [b] which is of type [boolean]"
)]
#[case::wildcard(
    term("w", "a"),
    "Cannot extract a term from a query on [w] which is of type [wildcard]"
)]
#[case::metadata(
    term("_id", "1"),
    "Cannot extract a term from a query on [_id] which is of type [_id]"
)]
#[case::prefix(
    json!({"span_multi": {"match": {"prefix": {"k": "a"}}}}),
    "Can only use span prefix queries on text fields - not on [k] which is of type [keyword]"
)]
#[case::pattern_of_a_wildcard(
    json!({"span_multi": {"match": {"wildcard": {"w": "a*"}}}}),
    "unsupported inner query, should be org.apache.lucene.search.MultiTermQuery but was org.opensearch.index.mapper.WildcardFieldMapper$WildcardMatchingQuery"
)]
#[case::range_of_keywords(
    json!({"span_multi": {"match": {"range": {"k": {"gte": "a"}}}}}),
    "unsupported inner query, should be org.apache.lucene.search.MultiTermQuery but was org.apache.lucene.search.IndexOrDocValuesQuery"
)]
#[case::range_of_numbers(
    json!({"span_multi": {"match": {"range": {"_seq_no": {"gte": 1}}}}}),
    "unsupported inner query, should be org.apache.lucene.search.MultiTermQuery but was org.opensearch.search.approximate.ApproximateScoreQuery"
)]
#[case::near_another_field(
    near(&[term("t", "a"), term("u", "b")], 1),
    "Cannot add clause u:b to SpanNearQuery for field t"
)]
#[case::gap_of_another_field(
    near(&[term("t", "a"), json!({"span_gap": {"u": 1}})], 1),
    "[span_near] clauses must have same field"
)]
#[case::one_of_two_fields(
    json!({"span_or": {"clauses": [term("t", "a"), term("u", "b")]}}), "Clauses must have same field."
)]
#[case::without_another_field(
    json!({"span_not": {"include": term("t", "a"), "exclude": term("u", "b")}}),
    "Clauses must have same field."
)]
#[case::around_another_field(
    json!({"span_containing": {"big": term("t", "a"), "little": term("u", "b")}}),
    "big and little not same field"
)]
#[case::within_another_field(
    json!({"span_within": {"big": term("t", "a"), "little": term("u", "b")}}),
    "big and little not same field"
)]
fn what_a_field_cannot_answer(texts: Texts, #[case] query: Value, #[case] why: &str) {
    assert_eq!(
        texts.found(&query),
        format!("! failed to create query: {why}")
    );
}

#[rstest]
fn a_gap_needs_an_order(texts: Texts) {
    let clauses = [term("t", "a"), json!({"span_gap": {"t": 1}})];
    let query = json!({"span_near": {"clauses": clauses, "in_order": false}});
    let why = "! failed to create query: Gaps can only be added to ordered near queries";

    assert_eq!(texts.found(&query), why);
}

#[test]
fn a_gap_is_a_clause_of_near_only() {
    check_refused(
        r#"[["{\"span_gap\": {\"t\": 1}}", "[span_gap] can only be a clause of [span_near]"]]"#,
        str::to_owned,
    );
}

#[rstest]
#[case::near(near(&[term("t", "a"), term("t", "b")], 0), "<a> <b> d a c b b d")]
#[case::pattern(json!({"span_multi": {"match": {"wildcard": {"t": "?"}}}}), "<a> <b> <d> <a> <c> <b> <b> <d>")]
#[case::fuzzy(json!({"span_multi": {"match": {"fuzzy": {"t": {"value": "ax", "fuzziness": 1}}}}}), "<a> b d <a> c b b d")]
#[case::range(json!({"span_multi": {"match": {"range": {"t": {"gt": "b"}}}}}), "a b <d> a <c> b b <d>")]
#[case::prefix(json!({"span_multi": {"match": {"prefix": {"t": {"value": "a"}}}}}), "<a> b d <a> c b b d")]
#[case::without(
    json!({"span_not": {"include": term("t", "b"), "exclude": term("t", "d"), "post": 1}}),
    "a b d a c <b> b d"
)]
#[case::first(json!({"span_first": {"match": term("t", "a"), "end": 2}}), "<a> b d a c b b d")]
#[case::containing(
    json!({"span_containing": {"big": near(&[term("t", "d"), term("t", "b")], 2), "little": term("t", "c")}}),
    "a b <d> a <c> <b> b d"
)]
#[case::one_of(json!({"span_or": {"clauses": [term("t", "c"), term("t", "d")]}}), "a b <d> a <c> b b <d>")]
#[case::a_pattern_in_any_case(
    json!({"span_multi": {"match": {"wildcard": {"t": {"value": "A*", "case_insensitive": true}}}}}),
    "<a> b d <a> c b b d"
)]
// The words of a query with a masked field are marked wherever they are, each in its own field.
#[case::masked(
    near(&[term("t", "a"), json!({"field_masking_span": {"query": term("u", "b"), "field": "t"}})], 0),
    "<a> b d <a> c b b d"
)]
fn the_words_of_the_spans_are_marked(texts: Texts, #[case] query: Value, #[case] marked: &str) {
    texts.write(
        "90",
        &json!({"t": "a b d a c b b d", "u": "a b d a c b b d"}),
    );
    assert_eq!(texts.marked(&query, "90"), marked);
}

/// OpenSearch finds nothing by an alias.
#[rstest]
#[case::a_word(term("al", "a"), term("t", "a"))]
#[case::a_pattern(
    json!({"span_multi": {"match": {"wildcard": {"al": "a*"}}}}),
    json!({"span_multi": {"match": {"wildcard": {"t": "a*"}}}}),
)]
#[case::a_range(
    json!({"span_multi": {"match": {"range": {"al": {"lt": "b"}}}}}),
    json!({"span_multi": {"match": {"range": {"t": {"lt": "b"}}}}}),
)]
#[case::a_fuzzy_word(
    json!({"span_multi": {"match": {"fuzzy": {"al": "ab"}}}}),
    json!({"span_multi": {"match": {"fuzzy": {"t": "ab"}}}}),
)]
fn an_alias_is_its_field(texts: Texts, #[case] alias: Value, #[case] field: Value) {
    let found = texts.found(&field);
    assert_ne!(found, "");
    assert_eq!(texts.found(&alias), found);
}

/// Its words are in the objects, which only `nested` looks into.
#[rstest]
fn a_field_of_nested_objects_is_not_one_of_the_document(texts: Texts) {
    texts.write("90", &json!({"o": [{"x": "a b"}]}));
    let query = near(&[term("o.x", "a"), term("o.x", "b")], 0);
    assert_eq!(texts.found(&query), "");
    let nested = json!({"nested": {"path": "o", "query": query}});
    assert!(texts.found(&nested).starts_with("90:"));
}

/// Nothing says how to weigh them there: OpenSearch fails with a `NullPointerException`.
#[rstest]
#[case::unmapped("nope")]
#[case::without_texts("k")]
fn spans_masked_as_a_field_without_texts_are_nowhere(texts: Texts, #[case] field: &str) {
    let mask = |word| json!({"field_masking_span": {"query": term("t", word), "field": field}});
    assert_eq!(texts.found(&near(&[mask("a"), mask("b")], 9)), "");
}

/// `count` words, each its own.
fn words(count: usize) -> Vec<String> {
    (0..count).map(|word| format!("w{word:04}")).collect()
}

const TOO_MANY_CLAUSES: &str =
    "! Query contains too many nested clauses; maxClauseCount is set to 1024";

/// The numbers are those at which OpenSearch starts to refuse.
#[rstest]
#[case::clauses(1025, "")]
#[case::one_clause_more(1026, TOO_MANY_CLAUSES)]
fn many_clauses(texts: Texts, #[case] count: usize, #[case] found: &str) {
    let clauses: Vec<Value> = words(count).iter().map(|word| term("t", word)).collect();
    assert_eq!(
        texts.found(&json!({"span_or": {"clauses": clauses}})),
        found
    );
}

#[rstest]
#[case::a_pattern(json!({"wildcard": {"t": "w*"}}))]
#[case::a_prefix(json!({"prefix": {"t": "w"}}))]
fn many_words(texts: Texts, #[case] like: Value) {
    let query = json!({"span_multi": {"match": like}});
    texts.write("90", &json!({"t": words(1024)}));
    assert!(texts.found(&query).starts_with("90:"));

    texts.write("90", &json!({"t": words(1025)}));
    assert_eq!(
        texts.found(&query),
        "! [t:w* ] exceeds maxClauseCount [ Boolean maxClauseCount is set to 1024]"
    );
}

#[rstest]
#[case::found("1", true)]
#[case::not_found("2", false)]
fn a_score_is_explained(texts: Texts, #[case] id: &str, #[case] matches: bool) {
    let query = near(&[term("t", "a"), term("t", "b")], 2);
    let (found, tree) = texts.explained(&query, id);

    assert_eq!(found, matches);
    if matches {
        let shown = tree["description"].as_str().unwrap();
        assert!(
            shown.starts_with("weight(spanNear([t:a, t:b], 2, true) in "),
            "{shown}"
        );
        assert_eq!(tree["details"][0]["details"].as_array().unwrap().len(), 2);
    }
}
