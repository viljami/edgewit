use edgewit_transform::{
    definition::Definition,
    state::{State, Status},
};
use rstest::rstest;
use serde_json::{Value, json};

use super::{remove, write};
use crate::transforms::store::Stored;

fn definition(changes: &Value) -> Definition {
    let mut transform = json!({
        "schedule": {"interval": {"period": 1, "unit": "Minutes"}},
        "description": "", "source_index": "s", "target_index": "t", "page_size": 1,
        "groups": [{"terms": {"source_field": "k"}}],
    });
    for (name, value) in changes.as_object().unwrap() {
        transform[name] = value.clone();
    }
    Definition::parse(&json!({ "transform": transform }), 0).unwrap()
}

/// `t` as its first version, which is on, and `off`.
fn stored() -> Stored {
    let mut stored = Stored::default();
    write(&mut stored, "t", (definition(&json!({})), None), None).unwrap();
    let off = definition(&json!({"enabled": false}));
    write(&mut stored, "off", (off, None), None).unwrap();
    stored
}

/// The words of OpenSearch 3.10.1.
#[rstest]
#[case(
    "t",
    None,
    409,
    "[t]: version conflict, document already exists (current version [1])"
)]
#[case("x", Some((0, 1)), 404, "Transform not found")]
#[case(
    "t",
    Some((9, 1)),
    409,
    "[t]: version conflict, required seqNo [9], primary term [1]. current document has seqNo [0] and primary term [1]"
)]
#[case(
    "t",
    Some((0, 2)),
    409,
    "[t]: version conflict, required seqNo [0], primary term [2]. current document has seqNo [0] and primary term [1]"
)]
fn a_write_that_does_not_fit_is_refused(
    #[case] id: &str,
    #[case] expected: Option<(i64, i64)>,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let new = (definition(&json!({})), None);
    let refusal = write(&mut stored(), id, new, expected).unwrap_err();
    assert_eq!((refusal.status, refusal.reason.as_str()), (status, reason));
}

#[test]
fn an_update_keeps_the_state() {
    let mut stored = stored();
    let state = State {
        metadata_id: Some("m".to_owned()),
        status: Status::Started,
        ..State::default()
    };
    stored.transforms.get_mut("t").unwrap().state = state.clone();
    let enabled_at = stored.get("t").unwrap().transform["enabled_at"].clone();
    let new = (definition(&json!({"page_size": 5})), None);
    let entry = write(&mut stored, "t", new, Some((0, 1))).unwrap();
    assert_eq!((entry.version, entry.seq_no, &entry.state), (2, 2, &state));
    assert_eq!(entry.transform["metadata_id"], "m");
    assert_eq!(entry.transform["enabled_at"], enabled_at);
    assert_eq!(entry.transform["page_size"], 5);
}

#[test]
fn transforms_that_are_on_are_deleted_only_by_force() {
    let mut stored = stored();
    let refusal = remove(
        &mut stored,
        &crate::ism::teams::Keeper::default(),
        "off,t,x",
        false,
    )
    .unwrap_err();
    assert_eq!(refusal.status, 409);
    assert_eq!(
        refusal.reason,
        "[t] transform(s) are enabled, please disable them before deleting them or set force flag"
    );
    assert_eq!(stored.transforms.len(), 2);

    let items = remove(
        &mut stored,
        &crate::ism::teams::Keeper::default(),
        "off,t,x",
        true,
    )
    .unwrap();
    let of = |item: &Value| {
        let item = &item["delete"];
        ["_id", "result", "status", "_version", "_seq_no"].map(|name| item[name].clone())
    };
    assert_eq!(
        items.iter().map(of).collect::<Vec<_>>(),
        [
            [
                json!("off"),
                json!("deleted"),
                json!(200),
                json!(2),
                json!(2)
            ],
            [json!("t"), json!("deleted"), json!(200), json!(2), json!(3)],
            [
                json!("x"),
                json!("not_found"),
                json!(404),
                json!(1),
                json!(4)
            ],
        ]
    );
    assert!(stored.transforms.is_empty());
}
