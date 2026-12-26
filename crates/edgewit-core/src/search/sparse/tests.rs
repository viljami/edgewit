use rstest::rstest;
use serde_json::{Value, json};

use super::parse;
use crate::{
    json_tree,
    mapping::Mappings,
    search::{describe::describe, query::Query},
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
