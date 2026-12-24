use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{held, mark};
use crate::{
    json_tree,
    mapping::Mappings,
    search::query::{self, Query},
};

#[fixture]
fn mappings() -> Mappings {
    let k = json!({"type": "keyword"});
    Mappings::parse(&json!({"properties": {
        "k": k, "t": {"type": "text"},
        "o": {"type": "nested", "properties": {"k": k, "t": {"type": "text"}, "v": {"type": "knn_vector", "dimension": 1}}},
        "r": {"type": "nested", "include_in_root": true, "properties": {"k": k}},
        "b": {"properties": {"k": k, "o": {"type": "nested", "properties": {"k": k}}}},
    }}))
    .unwrap()
}

fn parsed(query: &Value) -> Query {
    query::parse(&json_tree::parse(&query.to_string()).unwrap()).unwrap()
}

fn hidden() -> Value {
    json!({"term": {"o.k": "a"}})
}

/// How many clauses of `query` are marked.
fn marked(query: &Query) -> usize {
    format!("{query:?}").matches("Outside(").count()
}

#[rstest]
#[case::term(hidden(), 1)]
#[case::own(json!({"term": {"k": "a"}}), 0)]
#[case::included(json!({"term": {"r.k": "a"}}), 0)]
#[case::fuzzy(json!({"fuzzy": {"o.k": "a"}}), 1)]
#[case::own_fuzzy(json!({"fuzzy": {"k": "a"}}), 0)]
#[case::any_of_several(json!({"multi_match": {"query": "a", "fields": ["k", "o.k"]}}), 1)]
#[case::own_several(json!({"multi_match": {"query": "a", "fields": ["k", "t"]}}), 0)]
#[case::fields_as_one(json!({"combined_fields": {"query": "a", "fields": ["t", "o.t"]}}), 1)]
#[case::own_fields_as_one(json!({"combined_fields": {"query": "a", "fields": ["t"]}}), 0)]
#[case::no_fields(json!({"combined_fields": {"query": "a"}}), 0)]
#[case::like_a_text(json!({"more_like_this": {"like": "a", "fields": ["t", "o.t"]}}), 1)]
#[case::like_a_text_in_own_fields(json!({"more_like_this": {"like": "a", "fields": ["t"]}}), 0)]
#[case::like_a_text_in_no_fields(json!({"more_like_this": {"like": "a"}}), 0)]
#[case::one(json!({"exists": {"field": "o.k"}}), 1)]
#[case::object(json!({"exists": {"field": "b"}}), 1)]
#[case::own_object(json!({"exists": {"field": "r"}}), 0)]
#[case::pattern(json!({"exists": {"field": "b.*"}}), 1)]
#[case::own_pattern(json!({"exists": {"field": "b.k*"}}), 0)]
#[case::text(json!({"query_string": {"query": "o.k:a"}}), 0)]
#[case::vectors(json!({"knn": {"o.v": {"vector": [1], "k": 1}}}), 0)]
#[case::vectors_by_a_filter(json!({"knn": {"o.v": {"vector": [1], "k": 1, "filter": hidden()}}}), 1)]
#[case::every_clause(json!({"bool": {"must": [hidden()], "filter": [hidden()], "should": [hidden()], "must_not": [hidden()]}}), 4)]
#[case::best(json!({"dis_max": {"queries": [hidden(), hidden()]}}), 2)]
#[case::constant(json!({"constant_score": {"filter": hidden()}}), 1)]
#[case::boosting(json!({"boosting": {"positive": hidden(), "negative": hidden(), "negative_boost": 0.5}}), 2)]
#[case::scored(json!({"function_score": {"query": hidden(), "functions": [{"filter": hidden(), "weight": 2}]}}), 2)]
#[case::script(json!({"script_score": {"query": hidden(), "script": {"source": "knn_score", "lang": "knn"}}}), 1)]
#[case::nested(json!({"nested": {"path": "o", "query": hidden()}}), 0)]
fn clauses_on_objects_are_marked(mappings: Mappings, #[case] query: Value, #[case] clauses: usize) {
    let mut query = parsed(&query);
    mark(&mut query, &mappings);
    assert_eq!(marked(&query), clauses);
    let once = query.clone();
    mark(&mut query, &mappings);
    assert_eq!(query, once, "marked again");
}

#[rstest]
#[case::term(hidden(), None)]
#[case::object(json!({"exists": {"field": "b", "boost": 2}}), Some(json!({"constant_score": {"filter": {"bool": {"should": [{"exists": {"field": "b.k"}}]}}, "boost": 2}})))]
#[case::objects(json!({"exists": {"field": "o"}}), None)]
#[case::several(
    json!({"multi_match": {"query": "a", "fields": ["k^2", "o.k"]}}),
    Some(json!({"multi_match": {"query": "a", "fields": ["k^2"], "lenient": false}}))
)]
#[case::every_field(
    json!({"multi_match": {"query": "a", "fields": ["*"]}}),
    Some(json!({"multi_match": {"query": "a", "fields": ["r.k", "b.k", "k", "t"], "lenient": true}}))
)]
#[case::none_of_several(json!({"multi_match": {"query": "a", "fields": ["o.k", "b.o.k"]}}), None)]
#[case::like_a_text(
    json!({"more_like_this": {"like": "a", "fields": ["t", "o.t"]}}),
    Some(json!({"more_like_this": {"like": "a", "fields": ["t"]}}))
)]
#[case::like_a_text_in_objects(json!({"more_like_this": {"like": "a", "fields": ["o.t"]}}), None)]
#[case::fields_as_one(
    json!({"combined_fields": {"query": "a", "fields": ["t^2", "o.t"]}}),
    Some(json!({"combined_fields": {"query": "a", "fields": ["t^2"]}}))
)]
#[case::fuzzy(json!({"fuzzy": {"o.k": "a"}}), None)]
fn what_is_left_of_a_clause(mappings: Mappings, #[case] query: Value, #[case] left: Option<Value>) {
    let sorted = |query: Query| match query {
        Query::MultiMatch(mut query) => {
            query.fields.sort_by(|(a, _), (b, _)| a.cmp(b));
            Query::MultiMatch(query)
        }
        query => query,
    };
    let found = held(&parsed(&query), &mappings).map(sorted);
    assert_eq!(found, left.map(|left| sorted(parsed(&left))));
}

#[rstest]
fn a_fuzzy_clause_keeps_the_fields_of_documents(mappings: Mappings) {
    let Query::Fuzzy(mut query) = parsed(&json!({"fuzzy": {"k": "a"}})) else {
        panic!("a fuzzy clause");
    };
    let own = Query::Fuzzy(query.clone());
    query.fields.push(("o.k".to_owned(), 1.0));
    assert_eq!(held(&Query::Fuzzy(query), &mappings), Some(own));
}
