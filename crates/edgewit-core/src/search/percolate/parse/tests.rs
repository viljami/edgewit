use rstest::rstest;
use serde_json::{Value, json};

use super::parse;
use crate::{json_tree, search::query::Query};

fn parsed(more: &Value) -> Result<Query, String> {
    let mut query = json!({"field": "q"});
    for (name, value) in more.as_object().unwrap() {
        query[name] = value.clone();
    }
    parse(&json_tree::parse(&query.to_string()).unwrap()).map_err(|error| error.reason)
}

#[rstest]
#[case::one(json!({"document": {"b": 1, "a": 2}}), &["{\"a\":2,\"b\":1}"])]
#[case::several(json!({"documents": [{}, {"a": 1}]}), &["{}", "{\"a\":1}"])]
#[case::found(json!({"index": "i", "id": "1", "version": "3", "_edgewit_shape": {"a": 1}}), &["{\"a\":1}"])]
fn the_documents_are_kept_as_text(#[case] query: Value, #[case] documents: &[&str]) {
    let Ok(Query::Percolate(query)) = parsed(&query) else {
        panic!("no percolate");
    };
    let kept: Vec<&str> = query.documents.iter().map(|document| &**document).collect();
    assert_eq!(kept, documents);
}

#[rstest]
#[case::nothing(json!({}), "Required one of fields [document, documents, id], but none were specified. ")]
#[case::two_ways(json!({"document": {}, "id": "1"}), "The following fields are not allowed together: [document, id] ")]
#[case::no_index(json!({"id": "1"}), "Failed to build [percolate] after last required field arrived")]
#[case::no_documents(json!({"documents": []}), "Validation Failed: 1: index is missing;2: id is missing;")]
#[case::no_version(json!({"index": "i", "id": "1", "version": "x"}), "[1:45] [percolate] failed to parse field [version]")]
#[case::a_list_for_a_version(json!({"version": []}), "[1:24] [percolate] version doesn't support values of type: START_ARRAY")]
#[case::no_text(json!({"name": 1}), "[1:21] [percolate] name doesn't support values of type: VALUE_NUMBER")]
fn refused(#[case] query: Value, #[case] reason: &str) {
    assert_eq!(parsed(&query).unwrap_err(), reason);
}
