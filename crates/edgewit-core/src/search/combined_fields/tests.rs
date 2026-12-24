//! What `combined_fields` finds and refuses: `tests/found.json` has queries made at random, with the scores and the text
//! that OpenSearch 3.10.1 gave for each, and `tests/refused.json` what it refuses. More are in the compat tests
//! (`combined_fields.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::search::tests::recorded::{Recorded, Texts, check_refused};

fn recorded() -> Recorded<Value> {
    serde_json::from_str(include_str!("tests/found.json")).unwrap()
}

#[fixture]
fn texts() -> Texts {
    let synonyms = json!({"type": "synonym_graph", "synonyms": ["quick, fast", "new york, ny"]});
    let analysis = json!({
        "filter": {"syf": synonyms},
        "analyzer": {"sy": {"tokenizer": "standard", "filter": ["lowercase", "syf"]}},
    });
    let properties = json!({
        "t": {"type": "text"}, "u": {"type": "text"}, "v": {"type": "text"},
        "n": {"type": "text", "norms": false},
        "m": {"type": "text", "norms": false, "similarity": "boolean"},
        "s1": {"type": "text", "search_analyzer": "sy"},
        "s2": {"type": "text", "search_analyzer": "sy", "similarity": "boolean"},
        "w": {"type": "text", "index_options": "docs"},
        "k": {"type": "keyword"}, "o": {"type": "match_only_text"}, "al": {"type": "alias", "path": "t"},
    });
    let body = json!({"settings": {"analysis": analysis}, "mappings": {"properties": properties}});
    let texts = Texts::new(&body, &[], &[]);
    for (id, document) in recorded().texts.iter().enumerate() {
        texts.write(&id.to_string(), document);
    }
    texts
}

#[rstest]
fn queries_find_what_opensearch_finds(texts: Texts) {
    for answer in recorded().answers {
        let query = answer.query.clone();
        assert_eq!(texts.found(&query), answer.rounded(), "{query}");
        assert_eq!(Some(texts.shown(&query)), answer.shown, "{query}");
    }
}

#[test]
fn queries_are_refused_as_in_opensearch() {
    check_refused(include_str!("tests/refused.json"), str::to_owned);
}

fn asked(fields: &Value) -> Value {
    json!({"combined_fields": {"query": "quick zed", "fields": fields}})
}

#[rstest]
#[case::another_type(json!(["t", "k"]), "Field [k] of type [keyword] does not support [combined_fields] queries")]
#[case::without_scores(json!(["o"]), "Field [o] of type [match_only_text] does not support [combined_fields] queries")]
#[case::metadata(json!(["_id"]), "Field [_id] of type [_id] does not support [combined_fields] queries")]
#[case::another_analyzer(
    json!(["t", "s1"]),
    "All fields in [combined_fields] query must have the same search analyzer"
)]
#[case::less_than_once(json!(["t^0.5"]), "weight must be greater or equal to 1")]
fn fields_that_do_not_go_together(texts: Texts, #[case] fields: Value, #[case] why: &str) {
    let expected = format!("! failed to create query: {why}");
    assert_eq!(texts.found(&asked(&fields)), expected);
}

#[rstest]
fn some_fields_with_norms(texts: Texts) {
    assert_eq!(
        texts.found(&asked(&json!(["t", "n"]))),
        "! CombinedFieldQuery requires norms to be consistent across fields: some fields cannot  have norms enabled, \
         while others have norms disabled"
    );
}

#[rstest]
fn a_minimum_that_is_no_number(texts: Texts) {
    let query = json!({"combined_fields": {"query": "quick zed", "fields": ["t"], "minimum_should_match": "x"}});
    assert_eq!(
        texts.found(&query),
        "! failed to create query: For input string: \"x\""
    );
}

/// OpenSearch finds nothing by an alias.
#[rstest]
#[case::alone(json!(["al"]), json!(["t"]))]
#[case::beside_its_field(json!(["al^2", "t^3"]), json!(["t^3"]))]
fn an_alias_is_its_field(texts: Texts, #[case] alias: Value, #[case] field: Value) {
    let found = texts.found(&asked(&alias));
    assert_ne!(found, "");
    assert_eq!(found, texts.found(&asked(&field)));
}

#[rstest]
#[case::no_fields(json!({"query": "a"}), "unmapped fields []")]
#[case::unmapped(json!({"query": "a", "fields": ["x", "y"]}), "unmapped fields [x, y]")]
#[case::no_words(json!({"query": "!", "fields": ["t"]}), "Matching no documents because no terms present")]
fn queries_that_find_nothing(texts: Texts, #[case] query: Value, #[case] why: &str) {
    let query = json!({"combined_fields": query});
    assert_eq!(texts.found(&query), "");
    assert_eq!(texts.shown(&query), format!("MatchNoDocsQuery(\"{why}\")"));
}

/// Lucene takes a query of one word for that word.
#[rstest]
#[case::one_word("zebra", true)]
#[case::two_words("zebra lion", false)]
fn a_document_without_the_words_is_explained(
    texts: Texts,
    #[case] words: &str,
    #[case] is_one: bool,
) {
    let query = json!({"combined_fields": {"query": words, "fields": ["t", "u"]}});
    let (matches, tree) = texts.explained(&query, "1");
    assert!(!matches);
    assert_eq!(tree["description"] == "no matching term", is_one, "{tree}");
}

/// As without it.
#[rstest]
fn a_minimum_of_null(texts: Texts) {
    let mut query = asked(&json!(["t", "u"]));
    let without = texts.found(&query);
    query["combined_fields"]["minimum_should_match"] = Value::Null;
    assert_eq!(texts.found(&query), without);
}
