//! Aggregations on vectors, which have no values to count.

use rstest::rstest;
use serde_json::json;

use super::{Index, field};
use crate::{
    json_tree,
    search::{self, request},
};

#[rstest]
fn a_vector_is_not_aggregated(#[values("missing", "value_count", "terms")] kind: &str) {
    let index = Index::new(&field(1, json!({})));
    index.add(0, [json!({"v": [1]})]);
    let (targets, _) = index.engine.search_targets("a").unwrap();
    let body = json!({"aggs": {"a": {kind: {"field": "v"}}}}).to_string();
    let request = request::search(Some(&json_tree::parse(&body).unwrap()), None, None).unwrap();

    let refused = search::search(&targets, &request).map(|_| ()).unwrap_err();

    let why = format!("Field [v] of type [knn_vector] is not supported for aggregation [{kind}]");
    assert!(format!("{refused:?}").contains(&why), "{refused:?}");
}
