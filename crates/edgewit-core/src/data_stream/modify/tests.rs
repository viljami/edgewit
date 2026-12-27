use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{
    alias::Alias,
    data_stream::{TIMESTAMP, backing_name, select, timestamp_mapping, write_index},
    error::told::told,
    mapping::Mappings,
};

fn index(name: &str) -> IndexMeta {
    IndexMeta {
        mappings: Mappings::parse(&timestamp_mapping(TIMESTAMP)).unwrap(),
        ..IndexMeta::new(name).unwrap()
    }
}

/// The streams `logs` with two backing indices and the alias `all`, and `web` with one; the indices `old-9` and `plain`,
/// which has no timestamp.
fn indices() -> Indices {
    let backing = |stream: &str, number: u64| {
        let mut meta = index(&backing_name(stream, number));
        let aliases = [("all".to_owned(), Alias::default())];
        meta.move_to(Some(Backing {
            stream: stream.to_owned(),
            timestamp_field: TIMESTAMP.to_owned(),
            aliases: aliases.into_iter().filter(|_| stream == "logs").collect(),
        }));
        meta
    };
    [
        backing("logs", 1),
        backing("logs", 2),
        backing("web", 1),
        index("old-9"),
        IndexMeta::new("plain").unwrap(),
    ]
    .into_iter()
    .map(|meta| (meta.name.clone(), meta))
    .collect()
}

/// `+` or `-` for joining and leaving, the stream and the index.
fn changes(list: &[(char, &str, &str)]) -> Vec<Change> {
    let change = |(sign, stream, index): &(char, &str, &str)| Change {
        adds: *sign == '+',
        stream: (*stream).to_owned(),
        index: (*index).to_owned(),
    };
    list.iter().map(change).collect()
}

fn names(indices: &Indices, stream: &str) -> Vec<String> {
    let members = members(indices, stream).into_iter();
    members.map(|meta| meta.name.clone()).collect()
}

#[test]
fn an_index_with_a_name_of_its_own_is_the_oldest() {
    let mut indices = indices();
    apply(&mut indices, &changes(&[('+', "logs", "old-9")])).unwrap();

    let all = ["old-9", ".ds-logs-000001", ".ds-logs-000002"];
    assert_eq!(names(&indices, "logs"), all);
    assert_eq!(write_index(&indices, "logs").unwrap().name, all[2]);
    let stream = &select(&indices, Some("logs")).unwrap()[0];
    assert_eq!(stream.generation(), 2);
    assert_eq!(stream.indices[0].name, "old-9");
    let joined = &indices["old-9"];
    assert!(joined.settings.hidden() && joined.has_stream_alias("all"));
    assert!(joined.aliases.contains_key("all"));
}

#[test]
fn an_index_that_leaves_is_one_of_its_own() {
    let mut indices = indices();
    let own = indices.get_mut(".ds-logs-000001").unwrap();
    own.aliases.insert("own".to_owned(), Alias::default());
    apply(&mut indices, &changes(&[('-', "logs", ".ds-logs-000001")])).unwrap();

    assert_eq!(names(&indices, "logs"), [".ds-logs-000002"]);
    let left = &indices[".ds-logs-000001"];
    assert_eq!(left.stream(), None);
    assert!(!left.settings.hidden());
    assert_eq!(left.aliases.keys().collect::<Vec<_>>(), ["own"]);
}

#[rstest]
#[case::leaves_first(&[('-', "logs", ".ds-logs-000001"), ('+', "web", ".ds-logs-000001")])]
#[case::joins_first(&[('+', "web", ".ds-logs-000001"), ('-', "logs", ".ds-logs-000001")])]
fn an_index_moves_to_another_stream(#[case] list: &[(char, &str, &str)]) {
    let mut indices = indices();
    apply(&mut indices, &changes(list)).unwrap();

    assert_eq!(names(&indices, "logs"), [".ds-logs-000002"]);
    assert_eq!(
        names(&indices, "web"),
        [".ds-logs-000001", ".ds-web-000001"]
    );
    let moved = &indices[".ds-logs-000001"];
    assert!(moved.settings.hidden() && moved.aliases.is_empty());
}

#[test]
fn joining_twice_or_joining_and_leaving_changes_nothing() {
    let mut indices = indices();
    let before = indices.clone();
    let list = [
        ('+', "logs", ".ds-logs-000001"),
        ('+', "logs", "old-9"),
        ('-', "logs", "old-9"),
    ];
    apply(&mut indices, &changes(&list)).unwrap();
    assert_eq!(indices, before);
}

#[rstest]
#[case::no_stream(&[('+', "none", "old-9")], "data stream [none] not found")]
#[case::no_index(&[('+', "logs", "none")], "index [none] not found")]
#[case::no_member(&[('-', "logs", "old-9")], "index [old-9] is not part of data stream [logs]")]
#[case::left_already(
    &[('-', "logs", ".ds-logs-000001"), ('-', "logs", ".ds-logs-000001")],
    "index [.ds-logs-000001] is not part of data stream [logs]"
)]
#[case::the_write_index(
    &[('+', "logs", "old-9"), ('-', "logs", ".ds-logs-000002")],
    "cannot remove backing index [.ds-logs-000002] of data stream [logs] because it is the write index"
)]
#[case::the_last_one(
    &[('-', "web", ".ds-web-000001")],
    "cannot remove backing index [.ds-web-000001] of data stream [web] because it is the last backing index; delete the \
     data stream instead"
)]
#[case::no_timestamp(
    &[('+', "logs", "plain")],
    "index [plain] cannot be added as a backing index because it does not have a [@timestamp] field mapped as a date \
     type"
)]
#[case::of_two_streams(
    &[('+', "web", ".ds-logs-000001")],
    "index [.ds-logs-000001] cannot be a backing index of more than one data stream, but is claimed by [logs] and [web]"
)]
#[case::of_two_changed_streams(
    &[('+', "web", "old-9"), ('+', "logs", "old-9")],
    "index [old-9] cannot be a backing index of more than one data stream, but is claimed by [logs] and [web]"
)]
fn a_change_that_cannot_be_done_says_why(#[case] list: &[(char, &str, &str)], #[case] why: &str) {
    let refused = apply(&mut indices(), &changes(list)).unwrap_err();
    assert_eq!(told(&refused), format!("illegal_argument_exception {why}"));
}

#[test]
fn actions_are_read_in_order() {
    let action = |verb: &str| json!({verb: {"data_stream": "logs", "index": "old-9"}});
    let body = json!({"actions": [action(ADD), action(REMOVE)]}).to_string();
    let expected = changes(&[('+', "logs", "old-9"), ('-', "logs", "old-9")]);
    assert_eq!(parse(body.as_bytes()).unwrap(), expected);
}

#[test]
fn a_list_of_another_name_is_refused() {
    let refused = parse(br#"{"changes":[]}"#).unwrap_err();
    let why = "illegal_argument_exception unexpected field [changes], only [actions] is supported";
    assert_eq!(told(&refused), why);
}

/// The texts are OpenSearch 3.10.1's, apart from the last two: it answers them with the token after the number, and with a
/// 500.
#[rstest]
#[case::no_index(
    r#"{"add_backing_index":{"data_stream":"hds"}}"#,
    "x_content_parse_exception [1:54] [data_stream_action] failed to parse field [add_backing_index] <- \
     illegal_argument_exception Required [index]"
)]
#[case::no_stream(
    r#"{"add_backing_index":{"index":"hds"}}"#,
    "x_content_parse_exception [1:48] [data_stream_action] failed to parse field [add_backing_index] <- \
     illegal_argument_exception Required [data_stream]"
)]
#[case::unknown_action(
    r#"{"x":{"data_stream":"hds","index":"a"}}"#,
    "x_content_parse_exception [1:14] [data_stream_action] unknown field [x]"
)]
#[case::unknown_field(
    r#"{"add_backing_index":{"data_stream":"hds","index":"a","x":1}}"#,
    "x_content_parse_exception [1:71] [data_stream_action] failed to parse field [add_backing_index] <- \
     x_content_parse_exception [1:67] [add_backing_index] unknown field [x]"
)]
#[case::no_object(
    r#"{"add_backing_index":null}"#,
    "x_content_parse_exception [1:34] [data_stream_action] add_backing_index doesn't support values of type: VALUE_NULL"
)]
#[case::a_number(
    r#"{"add_backing_index":{"data_stream":1,"index":2}}"#,
    "x_content_parse_exception [1:49] [data_stream_action] failed to parse field [add_backing_index] <- \
     x_content_parse_exception [1:49] [add_backing_index] data_stream doesn't support values of type: VALUE_NUMBER"
)]
#[case::no_action(
    "1",
    "x_content_parse_exception [1:13] [data_stream_action] Expected START_OBJECT but was: VALUE_NUMBER"
)]
#[case::an_empty_one(
    "{}",
    "illegal_argument_exception an action needs [add_backing_index] or [remove_backing_index]"
)]
fn an_action_that_cannot_be_read_says_where(#[case] action: &str, #[case] why: &str) {
    let refused = parse(format!(r#"{{"actions":[{action}]}}"#).as_bytes()).unwrap_err();
    assert_eq!(told(&refused), why);
}
