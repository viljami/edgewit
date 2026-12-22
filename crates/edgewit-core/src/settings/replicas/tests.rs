use rstest::rstest;

use crate::{error::ErrorKind, settings::IndexSettings};

#[rstest]
#[case::unset(serde_json::json!({}), false)]
#[case::document(serde_json::json!({"index.replication.type": "DOCUMENT"}), false)]
#[case::segment(serde_json::json!({"index.replication.type": "SEGMENT"}), true)]
#[case::nested(serde_json::json!({"index": {"replication": {"type": "SEGMENT"}}}), true)]
#[case::plain(serde_json::json!({"replication.type": "SEGMENT"}), true)]
fn replication_type_is_read_at_creation(#[case] body: serde_json::Value, #[case] segment: bool) {
    assert_eq!(
        IndexSettings::parse(&body).unwrap().segment_replication,
        segment
    );
}

#[rstest]
#[case::lower_case("segment")]
#[case::unknown("OTHER")]
fn replication_type_refuses_what_opensearch_cannot_parse(#[case] value: &str) {
    let err =
        IndexSettings::parse(&serde_json::json!({"index.replication.type": value})).unwrap_err();
    assert_eq!(
        (err.kind, err.reason),
        (
            ErrorKind::IllegalArgumentException,
            format!("Could not parse ReplicationStrategy for [{value}]")
        )
    );
}

#[test]
fn document_replication_is_not_stored() {
    let settings =
        IndexSettings::parse(&serde_json::json!({"replication.type": "DOCUMENT"})).unwrap();
    let stored = serde_json::to_value(&settings).unwrap();
    assert!(stored.get("segment_replication").is_none(), "{stored}");
}
