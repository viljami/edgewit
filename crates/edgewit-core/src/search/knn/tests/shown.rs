//! What a user whose role hides documents learns from the nearest vectors: nothing of the hidden ones, not even that one
//! is nearer than theirs.

use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Index, field};
use crate::{
    json_tree,
    restrict::{Restriction, apply},
    search::{self, SearchResult, query, request},
};

/// Documents of `eve`, and nearer to 0 than each of them one of somebody else.
fn index(params: Value) -> Index {
    let index = Index::new(&field(2, params));
    index.add(
        0,
        (0..10).map(|n| {
            let owner = ["bob", "eve"][n % 2];
            let v = json!([n, 0]);
            json!({"k": owner, "v": v, "n": [{"v": v, "k": "a", "m": {"v": v}}, {"v": [90, 0], "k": "b"}]})
        }),
    );
    index
}

/// What the user of the role with the query `role` gets.
fn search(index: &Index, role: &Value, body: &Value) -> SearchResult {
    let role = query::parse(&json_tree::parse(&role.to_string()).unwrap()).unwrap();
    let (targets, filters) = index.engine.search_targets("a").unwrap();
    let restrictions = BTreeMap::from([("a".to_owned(), Restriction::new(vec![role], &[]))]);
    let (targets, filters) = apply(targets, filters, &restrictions);
    let node = json_tree::parse(&body.to_string()).unwrap();
    let mut parsed = request::search(Some(&node), None, None).unwrap();
    parsed.filters = filters;
    search::search(&targets, &parsed).unwrap()
}

fn ids(found: &SearchResult) -> Vec<&str> {
    let hits = found.hits.iter();
    hits.map(|hit| hit["_id"].as_str().unwrap()).collect()
}

fn nested(query: &Value) -> Value {
    json!({"nested": {"path": "n", "query": query}})
}

#[rstest]
#[case::any(json!({"knn": {"v": {"vector": [0, 0], "k": 2}}}))]
#[case::filtered(json!({"knn": {"v": {"vector": [0, 0], "k": 2, "filter": {"ids": {"values": ["0", "1", "2", "3"]}}}}}))]
#[case::of_objects(nested(&json!({"knn": {"n.v": {"vector": [0, 0], "k": 2}}})))]
#[case::of_some_objects(nested(&json!({"knn": {"n.v": {"vector": [0, 0], "k": 2, "filter": nested(&json!({"term": {"n.k": "a"}}))}}})))]
fn hidden_documents_take_no_place_among_the_nearest(
    #[case] query: Value,
    #[values(json!({}), json!({"mode": "on_disk"}))] params: Value,
    #[values(
        json!({"term": {"k": "eve"}}),
        json!({"bool": {"must_not": {"term": {"k": "bob"}}, "filter": {"nested": {"path": "n", "query": {"term": {"n.k": "a"}}}}}})
    )]
    role: Value,
) {
    let index = index(params);

    let found = search(&index, &role, &json!({"query": query}));

    assert_eq!(ids(&found), ["1", "3"]);
}

/// The objects that an aggregation reads are those of documents that are shown.
#[test]
fn aggregations_count_the_nearest_of_the_documents_shown() {
    let near = json!({"filter": {"knn": {"v": {"vector": [0, 0], "k": 2}}}, "aggs": {"o": {"terms": {"field": "k"}}}});
    let near_objects = json!({"nested": {"path": "n"}, "aggs": {"near": {"filter": {"knn": {"n.v": {"vector": [0, 0], "k": 2}}}}}});
    let deeper =
        json!({"nested": {"path": "n.m", "query": {"knn": {"n.m.v": {"vector": [0, 0], "k": 2}}}}});
    let near_deeper = json!({"nested": {"path": "n"}, "aggs": {"near": {"filter": deeper}}});
    let body =
        json!({"size": 0, "aggs": {"near": near, "objects": near_objects, "deeper": near_deeper}});

    let found = search(&index(json!({})), &json!({"term": {"k": "eve"}}), &body);

    let aggs = found.aggregations.unwrap();
    assert_eq!(
        aggs["near"]["o"]["buckets"],
        json!([{"key": "eve", "doc_count": 2}])
    );
    assert_eq!(aggs["objects"]["near"]["doc_count"], 2);
    assert_eq!(aggs["deeper"]["near"]["doc_count"], 2);
}

/// Such a role shows the nearest of all documents.
#[test]
fn a_role_can_be_a_search_for_the_nearest_itself() {
    let nearest = |k: usize| json!({"knn": {"v": {"vector": [0, 0], "k": k}}});

    let found = search(
        &index(json!({})),
        &nearest(3),
        &json!({"query": nearest(9)}),
    );

    assert_eq!(ids(&found), ["0", "1", "2"]);
}
