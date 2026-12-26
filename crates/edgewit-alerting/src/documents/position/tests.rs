use super::*;

const THEN: i64 = 1000;

fn index(name: &str, uuid: &str, created: i64) -> Index {
    Index {
        name: name.to_owned(),
        uuid: uuid.to_owned(),
        created,
        shards: 2,
    }
}

/// The positions of a monitor that looked at `logs` at [`THEN`].
fn looked() -> Positions {
    let mut positions = Positions::new(0);
    let logs = index("logs", "u1", 5);
    positions.set(&logs, vec![7, 9]);
    positions.finish(THEN, &[logs]);
    positions
}

#[test]
fn a_monitor_goes_on_where_it_was() {
    let positions = looked();
    let start = positions.start(&index("logs", "u1", 5));
    assert_eq!(start, Start::After(vec![7, 9]));
}

/// Such as the next index of a data stream.
#[test]
fn an_index_made_since_starts_with_its_first_document() {
    let positions = looked();
    let beginning = Start::After(vec![BEGINNING; 2]);
    assert_eq!(positions.start(&index("more", "u2", THEN + 1)), beginning);
    assert_eq!(positions.start(&index("more", "u2", THEN)), Start::Now);
    assert_eq!(positions.start(&index("logs", "u2", 5)), beginning);
    let mut wider = index("logs", "u1", 5);
    wider.shards = 3;
    assert_eq!(positions.start(&wider), Start::After(vec![BEGINNING; 3]));
}

#[test]
fn an_index_that_is_gone_is_forgotten() {
    let mut positions = looked();
    let more = index("more", "u2", 5);
    assert!(!positions.knows(&more));
    positions.set(&more, vec![1, 1]);
    assert!(positions.knows(&more));
    positions.finish(THEN, std::slice::from_ref(&more));
    assert!(positions.knows(&more));
    assert!(!positions.knows(&index("logs", "u1", 5)));
}

#[test]
fn positions_are_kept_as_opensearch_keeps_them() {
    let kept = looked().render("m1");
    let expected = json!({"metadata": {
        "monitor_id": "m1",
        "last_run_context": {
            "logs": {"index": "logs", "shards_count": 2, "0": 7, "1": 9, "uuid": "u1"},
        },
        "last_run_time": THEN,
    }});
    assert_eq!(kept, expected);
    assert_eq!(Positions::read(&kept), looked());
    assert_eq!(Positions::id("m1"), "m1-metadata");
    assert_eq!(Positions::read(&json!({})), Positions::default());
}

/// The first document of a shard is number 0, and a run looks at what comes after its position.
#[test]
fn the_beginning_is_before_the_first_document() {
    assert_eq!(BEGINNING, -1);
}
