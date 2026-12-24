//! `exists` with a pattern, or a metadata field that every document has.
//! <https://docs.opensearch.org/3.10/query-dsl/term/exists/>

use rstest::rstest;
use serde_json::{Value, json};

use super::search;

/// The pattern `*` alone is not here: OpenSearch refuses it for a field of its own, `_feature`.
#[rstest]
#[case::start(json!({"exists": {"field": "o*"}}), "0:1.000 1:1.000")]
#[case::in_an_object(json!({"exists": {"field": "o.*", "boost": 2}}), "0:2.000 1:2.000")]
#[case::end(json!({"exists": {"field": "*q"}}), "1:1.000")]
#[case::one_field(json!({"exists": {"field": "k*"}}), "0:1.000 1:1.000 4:1.000")]
#[case::alias(json!({"exists": {"field": "a*"}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::no_field(json!({"exists": {"field": "zz*"}}), "")]
#[case::id(json!({"exists": {"field": "_id"}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::index(json!({"exists": {"field": "_index"}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::version(json!({"exists": {"field": "_v*"}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::metadata_end(json!({"exists": {"field": "*_id"}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::nested(json!({"nested": {"path": "ne", "query": {"exists": {"field": "ne.*"}}}}), "2:1.000")]
#[case::nested_end(json!({"nested": {"path": "ne", "query": {"exists": {"field": "*z"}}}}), "2:1.000")]
#[tokio::test]
async fn a_pattern_finds_the_documents_with_any_of_its_fields(
    #[case] query: Value,
    #[case] expected: &str,
) {
    assert_eq!(search(&query).await, expected);
}
