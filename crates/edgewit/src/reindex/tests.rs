//! The `_bulk` body a cluster node writes a reindex batch with.

use edgewit_core::{
    bulk::{Action, Operation, Payload},
    if_match::IfMatch,
};

use super::ndjson;

#[test]
fn ndjson_names_the_pipeline_of_an_operation_that_has_one() {
    let operation = |pipeline: Option<&str>| Operation {
        action: Action::Index,
        index: "dst".into(),
        id: Some("1".into()),
        payload: Payload::Source(r#"{"a":1}"#.into()),
        pipeline: pipeline.map(str::to_owned),
        if_match: IfMatch::default(),
        routing: None,
    };
    assert_eq!(
        ndjson(&[operation(Some("p")), operation(None)]),
        concat!(
            r#"{"index":{"_id":"1","_index":"dst","pipeline":"p"}}"#,
            "\n",
            r#"{"a":1}"#,
            "\n",
            r#"{"index":{"_id":"1","_index":"dst"}}"#,
            "\n",
            r#"{"a":1}"#,
            "\n",
        )
    );
}
