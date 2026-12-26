use rstest::rstest;
use serde_json::{Value, json};

use super::parse;
use crate::{
    json_tree,
    mapping::Mappings,
    search::{
        describe::describe,
        query::Query,
        refused::{Refused, Why},
    },
    settings::IndexSettings,
};

fn read(body: &Value) -> Query {
    parse(&json_tree::parse(&body.to_string()).unwrap()).unwrap()
}

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "f": {"type": "rank_features"},
        "also": {"type": "alias", "path": "f"},
    }}))
    .unwrap()
}

#[rstest]
#[case::two(
    json!({"f": {"query_tokens": {"a": 1, "b": 2}, "boost": 3}}),
    "(FeatureQuery(field=f, feature=a, function=LinearFunction) \
     (FeatureQuery(field=f, feature=b, function=LinearFunction))^2.0)^3.0"
)]
#[case::by_an_alias(
    json!({"also": {"query_tokens": {"a": 1}}}),
    "FeatureQuery(field=f, feature=a, function=LinearFunction)"
)]
#[case::of_a_text(
    json!({"f": {"query_text": "b", "analyzer": "standard"}}),
    "FeatureQuery(field=f, feature=b, function=LinearFunction)"
)]
fn a_query_is_shown_as_lucene_does(#[case] body: Value, #[case] shown: &str) {
    assert_eq!(describe(&read(&body), &mappings()), shown);
}

/// OpenSearch asks the model. Edgewit cannot, and says what it takes instead.
#[test]
fn a_model_is_not_asked() {
    let body = json!({"f": {"query_text": "a", "model_id": "m"}});
    let refused = parse(&json_tree::parse(&body.to_string()).unwrap()).unwrap_err();
    assert_eq!(
        refused.reason,
        "[neural_sparse] cannot ask the model [m] for tokens: Edgewit takes them in [query_tokens], or makes them of \
         [query_text] with an [analyzer]"
    );
}

/// OpenSearch reads on, and tells of the place where it stops.
#[test]
fn a_query_names_a_field() {
    let refused = parse(&json_tree::parse("{}").unwrap()).unwrap_err();
    assert_eq!(
        refused.reason,
        "[neural_sparse] query doesn't support multiple fields, found [neural_sparse] and [null]"
    );
}

/// Where the reader is when a query is refused, which the query around it shows.
#[rstest]
#[case::weight(r#"{"f": {"query_tokens": {"a": "x"}}}"#, 30)]
#[case::flag(r#"{"f": {"query_tokens": {"a": true}}}"#, 30)]
#[case::second_field(r#"{"f": {"query_tokens": {"a": 1}}, "g": {}}"#, 35)]
#[case::no_filter(r#"{"f": {"method_parameters": {"filter": null}}}"#, 44)]
#[case::filter_before_another(r#"{"f": {"method_parameters": {"filter": null, "k": 1}}}"#, 46)]
#[case::nothing_to_find(r#"{"f": {}}"#, 9)]
#[case::a_text(r#"{"f": "x"}"#, 11)]
fn a_refusal_has_a_place(#[case] body: &str, #[case] column: usize) {
    let refused = parse(&json_tree::parse(body).unwrap()).unwrap_err();
    assert_eq!(refused.place().map(|pos| pos.col), Some(column));
}

/// Four bytes make a weight.
#[test]
fn a_short_payload_is_no_weight() {
    let settings = json!({"index": {"analysis": {
        "analyzer": {"bytes": {"tokenizer": "whitespace", "filter": ["raw"]}},
        "filter": {"raw": {"type": "delimited_payload", "encoding": "identity"}},
    }}});
    let mut mappings = mappings();
    let analyzers = IndexSettings::parse(&settings)
        .unwrap()
        .analyzers()
        .unwrap();
    mappings.bind(&analyzers).unwrap();
    let Query::Sparse(sparse) = read(&json!({"f": {"query_text": "a|xy", "analyzer": "bytes"}}))
    else {
        panic!("another query");
    };
    let why = Why::Argument("failed to parse query token weight from analyzer. ".to_owned());
    assert_eq!(
        sparse.on(&mappings),
        Query::Refused(Refused { field: None, why })
    );
}
