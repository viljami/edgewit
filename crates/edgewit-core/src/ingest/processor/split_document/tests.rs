//! What becomes of a document with a list.

use rstest::rstest;
use serde_json::json;

use super::{
    super::{
        Room,
        tests::{document, refusal, run_split},
    },
    *,
};
use crate::ingest::{Pipeline, geo::Databases};

fn split(options: &Value, source: &Value) -> Result<Vec<Value>, String> {
    run_split(&json!([{"split_document": options}]), source, &[])
}

#[test]
fn each_element_gets_a_document_with_the_other_fields() {
    let source = json!({"gateway": "g7", "m": [{"t": 21.5}, {"t": 3, "gateway": "own"}, 4]});
    assert_eq!(
        split(&json!({"field": "m"}), &source).unwrap(),
        [
            json!({"_index": "logs", "_id": "1-0", "gateway": "g7", "m": {"t": 21.5}}),
            json!({"_index": "logs", "_id": "1-1", "gateway": "g7", "m": {"t": 3, "gateway": "own"}}),
            json!({"_index": "logs", "_id": "1-2", "gateway": "g7", "m": 4}),
        ]
    );
    let targeted = split(&json!({"field": "m", "target_field": "a.b"}), &source).unwrap();
    assert_eq!(
        targeted[2],
        json!({"_index": "logs", "_id": "1-2", "gateway": "g7", "a": {"b": 4}})
    );
}

#[test]
fn the_fields_of_an_element_go_to_the_root() {
    let source = json!({"g": 1, "in": {"m": [{"t": 1}, {"t": 2, "g": 3, "_id": "x"}], "k": true}});
    assert_eq!(
        split(&json!({"field": "in.m", "add_to_root": true}), &source).unwrap(),
        [
            json!({"_index": "logs", "_id": "1-0", "g": 1, "in": {"k": true}, "t": 1}),
            json!({"_index": "logs", "_id": "x", "g": 3, "in": {"k": true}, "t": 2}),
        ]
    );
}

#[rstest]
#[case::missing(json!({}), "field [m] not present as part of path [m]")]
#[case::null(json!({"m": null}), "field [m] is null, cannot process it.")]
#[case::text(json!({"m": "a,b"}), "field [m] of type [java.lang.String] is not a list, so the document cannot be split by it")]
#[case::not_an_object(json!({"m": [{}, 5]}), "element [1] of field [m] is not an object, so its fields cannot be added to the root")]
fn what_cannot_be_split_fails(#[case] source: Value, #[case] reason: &str) {
    let failed = split(&json!({"field": "m", "add_to_root": true}), &source);
    assert_eq!(failed, Err(reason.to_owned()));
}

#[test]
fn a_document_without_a_list_stays_as_it_is_when_told_so() {
    let options = json!({"field": "m", "ignore_missing": true});
    let one = [json!({"_index": "logs", "_id": "1", "a": 1})];
    assert_eq!(split(&options, &json!({"a": 1})).unwrap(), one);
    assert_eq!(
        split(&options, &json!({"m": []})).unwrap(),
        Vec::<Value>::new()
    );
}

#[rstest]
#[case(json!({}), "[field] required property is missing")]
#[case(json!({"field": "m", "target_field": "t", "add_to_root": true}), "[target_field] Cannot set a target field while also setting `add_to_root` to true")]
fn wrong_options_are_refused(#[case] options: Value, #[case] reason: &str) {
    assert_eq!(refusal(&json!({"split_document": options})), reason);
}

#[test]
fn what_follows_runs_on_each_document() {
    let processors = json!([
        {"split_document": {"field": "rooms", "add_to_root": true}},
        {"pipeline": {"name": "sensors"}},
        {"set": {"field": "_id", "value": "{{room}}-{{s}}"}},
    ]);
    let sensors = json!({"processors": [
        {"split_document": {"field": "s"}},
        {"set": {"field": "at", "value": "{{_ingest._split}} {{_ingest.pipeline}}"}},
    ]});
    let source = json!({"rooms": [{"room": "a", "s": [1, 2]}, {"room": "b", "s": []}, {"room": "c", "s": [3]}]});
    let at = |id: &str, room: &str, s: u8, at: &str| json!({"_index": "logs", "_id": id, "room": room, "s": s, "at": at});
    assert_eq!(
        run_split(&processors, &source, &[("sensors", sensors)]).unwrap(),
        [
            at("a-1", "a", 1, "0 sensors"),
            at("a-2", "a", 2, "1 sensors"),
            at("c-3", "c", 3, "0 sensors"),
        ]
    );
}

#[test]
fn a_failure_of_one_part_is_handled_for_that_part_or_fails_them_all() {
    let list = json!({"m": [{"n": "1"}, {"n": "x"}, {"n": "3"}]});
    let split = json!({"split_document": {"field": "m", "add_to_root": true}});
    let convert = json!({"convert": {"field": "n", "type": "integer"}});
    let failed = run_split(&json!([split, convert]), &list, &[]);
    assert!(failed.unwrap_err().contains("[x]"));

    // The handlers of the pipeline end the run of the part that failed: `last` is not set there.
    let pipeline = json!({
        "processors": [split, convert, {"set": {"field": "last", "value": true}}],
        "on_failure": [{"set": {"field": "why", "value": "{{_ingest.on_failure_processor_type}}"}}],
    });
    let run = json!([{"pipeline": {"name": "p"}}]);
    let parts = run_split(&run, &list, &[("p", pipeline)]).unwrap();
    let shown = |part: &Value| (part["n"].clone(), part["last"].clone(), part["why"].clone());
    assert_eq!(
        parts.iter().map(shown).collect::<Vec<_>>(),
        [
            (json!(1), json!(true), Value::Null),
            (json!("x"), Value::Null, json!("convert")),
            (json!(3), json!(true), Value::Null),
        ]
    );
}

#[test]
fn a_document_that_fails_after_its_split_is_whole_for_who_handles_it() {
    let run = json!([{"pipeline": {"name": "p", "on_failure": [{"set": {"field": "failed", "value": true}}]}}]);
    let pipeline =
        json!({"processors": [{"split_document": {"field": "m"}}, {"fail": {"message": "no"}}]});
    assert_eq!(
        run_split(&run, &json!({"m": [1, 2]}), &[("p", pipeline)]).unwrap(),
        [json!({"_index": "logs", "_id": "1", "m": [1, 2], "failed": true})]
    );
}

#[test]
fn a_handler_may_split_and_its_parts_forget_the_failure() {
    let processors = json!([
        {"remove": {"field": "q", "on_failure": [{"split_document": {"field": "m"}}]}},
        {"set": {"field": "why", "value": "{{_ingest.on_failure_message}}"}},
    ]);
    let parts = run_split(&processors, &json!({"m": [1, 2]}), &[]).unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1]["why"], "");
}

#[test]
fn a_foreach_cannot_split() {
    let processors =
        json!([{"foreach": {"field": "m", "processor": {"split_document": {"field": "m"}}}}]);
    assert_eq!(
        run_split(&processors, &json!({"m": [1]}), &[]),
        Err("a document cannot be split in a [foreach] processor".to_owned())
    );
}

/// Splits a list of `count` nulls beside a text of `length`, with `room`. Answers the room left.
fn fill(count: usize, length: usize, room: Room) -> Result<Room, IndexError> {
    let body = json!({"processors": [{"split_document": {"field": "m"}}]});
    let pipeline = Pipeline::parse("p", &body, &Databases::default()).unwrap();
    let mut doc = document(&json!({"m": vec![Value::Null; count], "t": "x".repeat(length)}));
    let mut env = Env {
        room,
        ..Env::new(&|_| None)
    };
    pipeline.run("p", &mut doc, &mut env)?;
    Ok(env.room)
}

#[test]
fn a_document_becomes_only_as_many_as_there_is_room_for() {
    let whole = Room::default();
    let used = |left: Room| (whole.documents - left.documents, whole.bytes - left.bytes);
    let (documents, bytes) = used(fill(10_000, 0, whole).unwrap());
    assert_eq!(documents, 10_000);
    // `_index`, `_id` and `t`, each with 32 bytes, their names and texts.
    assert_eq!(bytes, 10_000 * (32 * 3 + 6 + 4 + 3 + 1 + 1));
    let too_many =
        "a document can be split into at most [10000] documents that take [67108864] bytes";
    for (count, length) in [(10_001, 0), (1000, 70_000)] {
        let refused = fill(count, length, whole).unwrap_err();
        assert_eq!(
            (refused.kind, refused.reason.as_str()),
            (ErrorKind::IllegalArgumentException, too_many)
        );
    }

    let little = Room {
        bytes: 1000,
        ..whole
    };
    assert_eq!(fill(2, 300, little).unwrap().bytes, 1000 - 2 * 411);
    let refused = fill(3, 300, little).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::RejectedExecutionException);

    let just_enough = Room {
        bytes: 2 * 411,
        ..whole
    };
    assert_eq!(fill(2, 300, just_enough).unwrap().bytes, 0);
    // 1,024 documents of 65,536 bytes: all that one document may become.
    assert_eq!(fill(1024, 65_536 - 111, whole).unwrap().bytes, 0);
}

#[test]
fn lists_and_objects_take_the_room_of_what_they_hold() {
    let fields = json!({"a": [1, "xy"], "o": {"k": "v"}});
    let list = 1 + 32 + 32 + (32 + 2);
    let object = 1 + 32 + (1 + 32 + 1);
    assert_eq!(size(fields.as_object().unwrap()), list + object);
}
