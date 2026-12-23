use rstest::rstest;
use serde_json::{Value, json};

use super::by_word;
use crate::{
    json_tree,
    mapping::Mappings,
    search::query::{self, Query},
};

fn stands_for(body: &Value) -> Option<Query> {
    let mappings = Mappings::parse(&json!({"properties": {
        "t": {"type": "text"}, "k": {"type": "keyword"}, "n": {"type": "long"}, "b": {"type": "binary"},
        "m": {"type": "match_only_text"},
    }}))
    .unwrap();
    let node = json_tree::parse(&body.to_string()).unwrap();
    let Query::Match(query) = query::parse(&node).unwrap() else {
        panic!("not a match: {body}")
    };
    by_word(&mappings, &query)
}

#[rstest]
#[case::whole_words(json!({"match": {"t": "quick fox"}}))]
#[case::no_word(json!({"match_bool_prefix": {"t": "!"}}))]
#[case::no_field(json!({"match_bool_prefix": {"nope": "fox"}}))]
#[case::unknown_analyzer(json!({"match_bool_prefix": {"t": {"query": "fox", "analyzer": "nope"}}}))]
#[case::punctuation_for_bytes(json!({"match_bool_prefix": {"b": "AQ=="}}))]
#[case::whole_bytes(json!({"match": {"b": "AQ"}}))]
#[case::start_of_a_number(json!({"match_bool_prefix": {"n": 1}}))]
fn these_stand_for_themselves(#[case] body: Value) {
    assert_eq!(stands_for(&body), None);
}

#[rstest]
#[case::one_word(
    json!({"match": {"t": {"query": "Fox", "fuzziness": 1, "boost": 2}}}),
    json!({"fuzzy": {"t": {"value": "fox", "fuzziness": 1, "boost": 2}}})
)]
#[case::whole_keyword(
    json!({"match": {"k": {"query": "Quick fox", "fuzziness": 1}}}),
    json!({"fuzzy": {"k": {"value": "Quick fox", "fuzziness": 1}}})
)]
#[case::number(
    json!({"match": {"n": {"query": 1, "fuzziness": 1}}}),
    json!({"fuzzy": {"n": {"value": 1, "fuzziness": 1}}})
)]
#[case::every_word(
    json!({"match": {"t": {"query": "quick fox", "fuzziness": 1, "operator": "and", "prefix_length": 2}}}),
    json!({"bool": {"must": [
        {"fuzzy": {"t": {"value": "quick", "fuzziness": 1, "prefix_length": 2}}},
        {"fuzzy": {"t": {"value": "fox", "fuzziness": 1, "prefix_length": 2}}},
    ]}})
)]
#[case::start_of_bytes(json!({"match_bool_prefix": {"b": "AQ"}}), json!({"prefix": {"b": "AQ"}}))]
#[case::last_word_is_a_prefix(
    json!({"match_bool_prefix": {"t": {"query": "quick fo", "minimum_should_match": 2, "boost": 3}}}),
    json!({"bool": {"should": [{"term": {"t": "quick"}}, {"prefix": {"t": "fo"}}], "minimum_should_match": 2, "boost": 3}})
)]
#[case::last_word_is_never_fuzzy(
    json!({"match_bool_prefix": {"t": {"query": "quick fo", "fuzziness": 2, "max_expansions": 7}}}),
    json!({"bool": {"should": [
        {"fuzzy": {"t": {"value": "quick", "fuzziness": 2, "max_expansions": 7}}}, {"prefix": {"t": "fo"}},
    ]}})
)]
fn each_word_is_a_query(#[case] body: Value, #[case] expected: Value) {
    let expected = query::parse(&json_tree::parse(&expected.to_string()).unwrap()).unwrap();
    assert_eq!(stands_for(&body), Some(expected));
}
