use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{data_stream::Backing, json_tree};

fn parsed(body: &Value) -> Query {
    let node = json_tree::parse(&body.to_string()).unwrap();
    crate::search::query::parse(&node).unwrap()
}

/// `body` on the index `logs-1`, which has the alias `web` and is of the data stream `traces`.
fn on_index(body: &Value) -> Result<Option<Query>, String> {
    let meta = IndexMeta {
        aliases: BTreeMap::from([("web".to_owned(), Alias::default())]),
        data_stream: Some(Backing {
            stream: "traces".to_owned(),
            timestamp_field: "at".to_owned(),
            aliases: BTreeMap::new(),
        }),
        ..IndexMeta::new("logs-1").unwrap()
    };
    rewritten(Names::of(&meta), &parsed(body)).map_err(|error| match error.kind {
        ErrorKind::QueryShardException => error.reason,
        _ => format!("failed to create query: {}", error.reason),
    })
}

#[rstest]
#[case::term(json!({"term": {"_id": "7"}}), &["7"], 1.0)]
#[case::boost(json!({"term": {"_id": {"value": "7", "boost": 3}}}), &["7"], 3.0)]
#[case::a_number(json!({"terms": {"_id": [7, "a"], "boost": 2}}), &["7", "a"], 2.0)]
#[case::no_words(json!({"match": {"_id": {"query": "a b", "operator": "and"}}}), &["a b"], 1.0)]
#[case::phrase(json!({"match_phrase": {"_id": {"query": "a b", "boost": 2}}}), &["a b"], 2.0)]
fn an_id_is_looked_up_whole(#[case] body: Value, #[case] ids: &[&str], #[case] boost: f32) {
    let values = ids.iter().map(|id| (*id).to_owned()).collect();
    assert_eq!(on_index(&body), Ok(Some(Query::Ids { values, boost })));
}

#[rstest]
#[case::name(json!({"term": {"_index": "logs-1"}}), true)]
#[case::other(json!({"term": {"_index": "logs-2"}}), false)]
#[case::start_alone(json!({"term": {"_index": "logs"}}), false)]
#[case::alias(json!({"term": {"_index": "web"}}), true)]
#[case::stream(json!({"term": {"_index": "traces"}}), true)]
#[case::star(json!({"match": {"_index": "l*-1"}}), true)]
#[case::all(json!({"term": {"_index": "_all"}}), true)]
#[case::date_math(json!({"term": {"_index": "<logs-1>"}}), true)]
#[case::another_date(json!({"term": {"_index": "<logs-{now/d}>"}}), false)]
#[case::case_matters(json!({"term": {"_index": "LOGS-1"}}), false)]
#[case::case_does_not(json!({"term": {"_index": {"value": "LOGS-1", "case_insensitive": true}}}), true)]
#[case::one_of(json!({"terms": {"_index": ["x", "web"]}}), true)]
#[case::none_of(json!({"terms": {"_index": ["x", "y"]}}), false)]
#[case::nothing(json!({"terms": {"_index": []}}), false)]
#[case::prefix(json!({"prefix": {"_index": "log"}}), true)]
#[case::other_prefix(json!({"prefix": {"_index": "ogs"}}), false)]
#[case::prefix_case(json!({"prefix": {"_index": {"value": "LOG", "case_insensitive": true}}}), true)]
#[case::wildcard(json!({"wildcard": {"_index": "*eb"}}), true)]
#[case::other_wildcard(json!({"wildcard": {"_index": "*x"}}), false)]
fn an_index_has_every_document_or_none(#[case] body: Value, #[case] has: bool) {
    let expected = if has {
        Query::MatchAll { boost: 1.0 }
    } else {
        Query::MatchNone
    };
    assert_eq!(on_index(&body), Ok(Some(expected)));
}

#[test]
fn a_match_on_the_index_keeps_its_boost() {
    let body = json!({"terms": {"_index": ["x", "web"], "boost": 4}});
    assert_eq!(on_index(&body), Ok(Some(Query::MatchAll { boost: 4.0 })));
}

#[rstest]
#[case::term(
    json!({"term": {"_seq_no": {"value": 5, "boost": 2}}}),
    json!({"range": {"_seq_no": {"gte": 5, "lte": 5, "boost": 2}}}),
)]
#[case::a_text(json!({"match": {"_seq_no": "5"}}), json!({"range": {"_seq_no": {"gte": 5, "lte": 5}}}))]
#[case::a_whole_fraction(json!({"term": {"_seq_no": 5.0}}), json!({"range": {"_seq_no": {"gte": 5, "lte": 5}}}))]
#[case::terms(
    json!({"terms": {"_seq_no": [1, "3"], "boost": 2}}),
    json!({"constant_score": {"boost": 2, "filter": {"bool": {"should": [
        {"range": {"_seq_no": {"gte": 1, "lte": 1}}},
        {"range": {"_seq_no": {"gte": 3, "lte": 3}}},
    ]}}}}),
)]
#[case::range(json!({"range": {"_seq_no": {"gt": "1", "lt": 4.0}}}), json!({"range": {"_seq_no": {"gt": 1, "lt": 4}}}))]
#[case::closed_range(json!({"range": {"_seq_no": {"gte": "1", "lte": "4"}}}), json!({"range": {"_seq_no": {"gte": 1, "lte": 4}}}))]
fn a_sequence_number_is_a_range_of_whole_numbers(#[case] body: Value, #[case] expected: Value) {
    assert_eq!(on_index(&body), Ok(Some(parsed(&expected))));
}

#[rstest]
#[case::another_field(json!({"term": {"k": "x"}}))]
#[case::whole_bounds(json!({"range": {"_seq_no": {"gt": 1}}}))]
#[case::another_kind(json!({"bool": {"must": [{"term": {"_id": "1"}}]}}))]
#[case::another_exists(json!({"exists": {"field": "_id"}}))]
#[case::another_fuzzy(json!({"fuzzy": {"k": "x"}}))]
fn any_other_query_stays(#[case] body: Value) {
    assert_eq!(on_index(&body), Ok(None));
}

#[rstest]
#[case::no_id(json!({"term": {"_id": ""}}), "failed to create query: Ids can't be empty")]
#[case::no_index(json!({"term": {"_index": ""}}), "failed to create query: no such index []")]
#[case::fraction(json!({"term": {"_seq_no": 1.5}}), "failed to create query: Value [1.5] has a decimal part")]
#[case::text_of_a_fraction(json!({"match": {"_seq_no": 1.0}}), "failed to create query: For input string: \"1.0\"")]
#[case::no_number(json!({"terms": {"_seq_no": [1, "x"]}}), "failed to create query: For input string: \"x\"")]
#[case::a_bound(json!({"range": {"_seq_no": {"lte": "x"}}}), "failed to create query: For input string: \"x\"")]
#[case::too_large(json!({"term": {"_seq_no": 1e30}}), "failed to create query: Value [1.0E30] is out of range for a long")]
#[case::range(
    json!({"range": {"_id": {"gt": "1"}}}),
    "failed to create query: Field [_id] of type [_id] does not support range queries",
)]
#[case::regexp(
    json!({"regexp": {"_index": ".*"}}),
    "Can only use regexp queries on keyword and text fields - not on [_index] which is of type [_index]",
)]
#[case::prefix(
    json!({"prefix": {"_id": "1"}}),
    "Can only use prefix queries on keyword and text fields - not on [_id] which is of type [_id]",
)]
#[case::fuzzy(
    json!({"fuzzy": {"_id": "1"}}),
    "failed to create query: Can only use fuzzy queries on keyword and text fields - not on [_id] which is of type [_id]",
)]
#[case::fuzzy_match(
    json!({"match": {"_index": {"query": "a", "fuzziness": 1}}}),
    "failed to create query: Can only use fuzzy queries on keyword and text fields - not on [_index] which is of type [_index]",
)]
#[case::phrase_prefix(
    json!({"match_phrase_prefix": {"_id": "1"}}),
    "failed to create query: Can only use phrase prefix queries on text fields - not on [_id] which is of type [_id]",
)]
#[case::letters(
    json!({"term": {"_seq_no": {"value": "1", "case_insensitive": true}}}),
    "[_seq_no] field which is of type [_seq_no], does not support case insensitive term queries",
)]
#[case::version(json!({"term": {"_version": 1}}), "The _version field is not searchable")]
#[case::source(json!({"match": {"_source": "x"}}), "The _source field is not searchable")]
#[case::has_source(json!({"exists": {"field": "_source"}}), "The _source field is not searchable")]
fn what_a_field_cannot_be_asked(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(on_index(&body), Err(reason.to_owned()));
}

#[test]
fn an_id_has_no_letters_to_compare() {
    let body = json!({"term": {"_id": {"value": "a", "case_insensitive": true}}});
    assert_eq!(on_index(&body), Ok(Some(Query::MatchNone)));
}

#[test]
fn a_lenient_query_finds_nothing_instead_of_failing() {
    let body = json!({"match": {"_seq_no": {"query": "x", "lenient": true}}});
    assert_eq!(on_index(&body), Ok(Some(Query::MatchNone)));
}
