//! What `common` finds: `tests/found.json` has queries made at random, with the scores that OpenSearch 3.10.1 gave on the
//! texts of `more_like_this`.

use rstest::{fixture, rstest};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    error::ErrorKind,
    json_tree,
    search::{
        request, search,
        tests::recorded::{Answer, Recorded, Texts},
    },
};

#[derive(Deserialize)]
struct Asked {
    answers: Vec<Answer>,
}

fn answers() -> Vec<Answer> {
    let asked: Asked = serde_json::from_str(include_str!("tests/found.json")).unwrap();
    asked.answers
}

#[fixture]
fn texts() -> Texts {
    let properties = json!({
        "t": {"type": "text", "fields": {"k": {"type": "keyword"}}}, "u": {"type": "text"},
        "e": {"type": "text", "analyzer": "english"}, "v": {"type": "text", "term_vector": "with_positions"},
        "k": {"type": "keyword"}, "m": {"type": "match_only_text"}, "al": {"type": "alias", "path": "t"},
        "i": {"type": "integer"}, "o": {"type": "nested", "properties": {"t": {"type": "text"}}},
    });
    let texts = Texts::new(&json!({"mappings": {"properties": properties}}), &[], &[]);
    let recorded = include_str!("../more_like_this/tests/found.json");
    let recorded: Recorded<Value> = serde_json::from_str(recorded).unwrap();
    for (id, document) in recorded.texts.iter().enumerate() {
        texts.write(&id.to_string(), document);
    }
    texts
}

#[rstest]
fn queries_find_what_opensearch_finds(texts: Texts) {
    for answer in answers() {
        let query = answer.query.clone();
        assert_eq!(texts.found(&query), answer.rounded(), "{query}");
    }
}

#[rstest]
fn queries_are_shown_as_lucene_shows_them(texts: Texts) {
    for answer in answers() {
        // An alias is followed before the query gets here.
        let is_alias = answer.query["common"].get("al").is_some();
        if let Some(shown) = answer.shown.as_ref().filter(|_| !is_alias) {
            assert_eq!(&texts.shown(&answer.query), shown, "{}", answer.query);
        }
    }
}

/// Scores that OpenSearch 3.10.1 gave.
#[rstest]
#[case::number(json!({"t": 5}), "")]
#[case::the_last_of_a_list(json!({"t": {"query": ["ba", "ce"]}}), "0:0.56934 1:0.38672 10:0.42450 13:0.32828 16:0.64506 18:0.64506 20:0.40473 21:0.40473")]
#[case::null_parameter(json!({"t": {"query": "zzz", "x": null}}), "")]
#[case::minimum_of_one_word_is_not_read(json!({"t": {"query": "zzz", "minimum_should_match": "x"}}), "")]
#[case::negative_cutoff(json!({"t": {"query": "zzz a", "cutoff_frequency": -1}}), "")]
#[case::cutoff_that_is_no_number(json!({"t": {"query": "ba da ce", "cutoff_frequency": "NaN"}}), "0:1.58510")]
#[case::number_field(json!({"i": "5"}), "")]
#[case::unmapped(json!({"nope": "a b"}), "")]
#[case::nested_from_outside(json!({"o.t": "ba da"}), "")]
#[case::no_words(json!({"t": {"query": "", "cutoff_frequency": 1}}), "")]
#[case::no_minimum(json!({"t": {"query": "ba ce", "minimum_should_match": "0"}}), "0:0.88031 1:0.69769 10:0.76585 13:0.73307 21:0.73018")]
#[case::pattern_for_a_field(json!({"t*": "ba"}), "")]
fn corners(texts: Texts, #[case] body: Value, #[case] found: &str) {
    assert_eq!(texts.found(&json!({ "common": body })), found);
}

#[rstest]
#[case::no_field(json!({}), ErrorKind::IllegalArgumentException, "field name is null or empty")]
#[case::empty_field(json!({"": "a"}), ErrorKind::IllegalArgumentException, "field name is null or empty")]
#[case::null(json!({"t": null}), ErrorKind::IllegalArgumentException, "text cannot be null")]
#[case::no_text(json!({"t": {"boost": 1}}), ErrorKind::IllegalArgumentException, "text cannot be null")]
#[case::null_text(json!({"t": {"query": null}}), ErrorKind::IllegalArgumentException, "text cannot be null")]
#[case::list(json!({"t": ["a"]}), ErrorKind::IllegalStateException, "Can't get text on a START_ARRAY at 1:25")]
#[case::two_fields(json!({"t": {"query": "a"}, "u": "b"}), ErrorKind::ParsingException, "[common] query doesn't support multiple fields, found [t] and [u]")]
#[case::unknown(json!({"t": {"query": "a", "x": 1}}), ErrorKind::ParsingException, "[common] query does not support [x]")]
#[case::object(json!({"t": {"query": {"a": 1}}}), ErrorKind::ParsingException, "[common] query does not support [query]")]
#[case::unknown_minimum(json!({"t": {"query": "a", "minimum_should_match": {"x": 1}}}), ErrorKind::ParsingException, "[common] query does not support [x] for [minimum_should_match]")]
#[case::null_minimum(json!({"t": {"query": "a", "minimum_should_match": {"low_freq": null}}}), ErrorKind::ParsingException, "[common] unexpected token type [VALUE_NULL] after [low_freq]")]
#[case::list_of_minimums(json!({"t": {"query": "a", "minimum_should_match": {"high_freq": [1]}}}), ErrorKind::ParsingException, "[common] unexpected token type [START_ARRAY] after [high_freq]")]
#[case::minimum(json!({"t": {"query": "ba zzz", "minimum_should_match": "x"}}), ErrorKind::NumberFormatException, "For input string: \"x\"")]
#[case::minimum_of_common_words(json!({"t": {"query": "ba ce", "minimum_should_match": {"high_freq": "x"}}}), ErrorKind::NumberFormatException, "For input string: \"x\"")]
#[case::analyzer(json!({"nope": {"query": "ba", "analyzer": "x"}}), ErrorKind::QueryShardException, "[common] analyzer [x] not found")]
#[case::operator(json!({"t": {"query": "a", "low_freq_operator": "x"}}), ErrorKind::IllegalArgumentException, "No enum constant org.opensearch.index.query.Operator.X")]
#[case::boost(json!({"t": {"query": "a", "boost": "x"}}), ErrorKind::NumberFormatException, "For input string: \"x\"")]
#[case::cutoff(json!({"t": {"query": "a", "cutoff_frequency": [1, "x"]}}), ErrorKind::NumberFormatException, "For input string: \"x\"")]
fn refused(texts: Texts, #[case] body: Value, #[case] kind: ErrorKind, #[case] why: &str) {
    let body = json!({"query": {"common": body}}).to_string();
    let parsed = request::search(Some(&json_tree::parse(&body).unwrap()), None, None);
    let error = match parsed {
        Ok(request) => {
            let failed = search(&texts.engine.targets("i").unwrap(), &request);
            failed.unwrap_err().detail.unwrap().cause.unwrap()
        }
        Err(error) => error,
    };
    assert_eq!((error.kind, error.reason.as_str()), (kind, why));
}
