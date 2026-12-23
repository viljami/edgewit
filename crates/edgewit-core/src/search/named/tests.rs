use serde_json::{Value, json};

use super::{NamedQueries, collecting, name};
use crate::{
    json_tree,
    search::{named::Named, query},
};

fn names(query: &Value) -> Vec<String> {
    let node = json_tree::parse(&query.to_string()).unwrap();
    let (parsed, named) = collecting(|| query::parse(&node));
    parsed.unwrap();
    named.into_iter().map(|named| named.name).collect()
}

#[test]
fn queries_are_named_where_opensearch_reads_it() {
    let query = json!({"bool": {
        "must": [{"term": {"k": {"value": "a", "_name": "term"}}}],
        "filter": {"terms": {"k": ["a"], "_name": "terms"}},
        "_name": "bool",
    }});

    assert_eq!(names(&query), ["terms", "term", "bool"]);
}

/// Its objects are not the documents of the queries around it.
#[test]
fn the_queries_inside_nested_are_not_those_of_the_request() {
    let inner = json!({"term": {"o.k": {"value": "a", "_name": "inside"}}});
    let query = json!({"bool": {"must": [
        {"nested": {"path": "o", "query": inner, "_name": "outside"}},
        {"match_all": {"_name": "after"}},
    ]}});

    assert_eq!(names(&query), ["outside", "after"]);
}

#[test]
fn a_query_parsed_for_nobody_is_not_kept() {
    let node = json_tree::parse(r#"{"match_all": {"_name": "x"}}"#).unwrap();
    query::parse(&node).unwrap();

    let ((), named) = collecting(|| ());

    assert_eq!(named, []);
}

#[test]
fn a_name_may_be_a_number_but_no_object() {
    for (given, expected) in [
        (json!("x"), Some("x")),
        (json!(7), Some("7")),
        (json!(true), Some("true")),
        (json!({}), None),
        (json!(null), None),
    ] {
        let node = json_tree::parse(&json!({"match_all": {"_name": given}}).to_string()).unwrap();
        let clause = &node.fields().unwrap()[0];

        assert_eq!(name(clause).as_deref(), expected, "{given}");
    }
}

#[test]
fn the_last_query_of_a_name_counts() {
    let named = |name: &str, boost: f32| Named {
        name: name.to_owned(),
        query: query::Query::MatchAll { boost },
    };
    let mut all = NamedQueries {
        queries: vec![named("a", 1.0), named("b", 1.0)],
        scored: false,
    };

    all.add(vec![named("a", 2.0), named("c", 1.0)]);

    let expected = [named("a", 2.0), named("b", 1.0), named("c", 1.0)];
    assert_eq!(all.queries, expected);
}
