//! The `_bulk` body a cluster node writes a reindex batch with: the pipeline, the routing and the source of each document.

use edgewit_core::{
    bulk::{Action, Operation, Payload},
    if_match::IfMatch,
    if_version::IfVersion,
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

/// A `routing` that was left out would put the copy on another shard, and a line break would end the source early.
#[test]
fn ndjson_keeps_the_routing_and_writes_the_source_on_one_line() {
    let operation = Operation {
        action: Action::Create,
        index: "dst".into(),
        id: Some("1".into()),
        payload: Payload::Source("{\n  \"a\": \"b\\nc\"\r\n}".into()),
        pipeline: None,
        if_match: IfMatch::default(),
        routing: Some("r".into()),
    };
    assert_eq!(
        ndjson(&[operation]),
        concat!(
            r#"{"create":{"_id":"1","_index":"dst","routing":"r"}}"#,
            "\n",
            r#"{   "a": "b\nc"  }"#,
            "\n",
        )
    );
}

/// The nodes that hold the shards learn of a copy's version, and of a name that must be an alias, from its line.
#[test]
fn ndjson_has_the_conditions_of_an_operation() {
    let mut versions = IfVersion::default();
    versions.set_type("external_gte").unwrap();
    let mut if_match = IfMatch::at(versions.of(7));
    if_match.alias_only = true;
    let operation = Operation {
        action: Action::Index,
        index: "dst".into(),
        id: Some("1".into()),
        payload: Payload::Source("{}".into()),
        pipeline: None,
        if_match,
        routing: None,
    };
    let action = r#"{"index":{"_id":"1","_index":"dst","require_alias":true,"version":7,"version_type":"external_gte"}}"#;
    assert_eq!(ndjson(&[operation]), format!("{action}\n{{}}\n"));
}
