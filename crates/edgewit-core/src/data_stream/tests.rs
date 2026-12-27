use rstest::rstest;
use serde_json::json;

use super::*;

const STREAM: &str = "logs-app";

fn backing(stream: &str, generation: u64) -> IndexMeta {
    IndexMeta {
        data_stream: Some(Backing {
            stream: stream.to_owned(),
            timestamp_field: TIMESTAMP.to_owned(),
            aliases: BTreeMap::new(),
        }),
        ..IndexMeta::new(&backing_name(stream, generation)).unwrap()
    }
}

/// `logs-app` with generations 2 and 1000000, `metrics` with one, and an index.
fn indices() -> Indices {
    [
        backing(STREAM, 1_000_000),
        backing(STREAM, 2),
        backing("metrics", 1),
        IndexMeta::new("index").unwrap(),
    ]
    .into_iter()
    .map(|meta| (meta.name.clone(), meta))
    .collect()
}

#[rstest]
#[case::a_backing_index(".ds-logs-app-000012", Some(STREAM))]
#[case::a_long_generation(".ds-logs-app-1000000", Some(STREAM))]
#[case::a_short_generation(".ds-logs-app-12", None)]
#[case::no_generation(".ds-logs-app", None)]
#[case::another_index("logs-app-000012", None)]
fn a_name_tells_the_stream(#[case] index: &str, #[case] stream: Option<&str>) {
    assert_eq!(stream_of(index), stream);
}

#[test]
fn the_newest_backing_index_takes_the_writes() {
    let indices = indices();
    let names: Vec<&str> = members(&indices, STREAM)
        .into_iter()
        .map(|meta| meta.name.as_str())
        .collect();

    assert_eq!(names, [".ds-logs-app-000002", ".ds-logs-app-1000000"]);
    assert_eq!(write_index(&indices, STREAM).unwrap().name, names[1]);
    assert_eq!(select(&indices, None).unwrap()[0].generation(), 1_000_000);
}

#[rstest]
#[case::every(None, Some(vec!["logs-app", "metrics"]))]
#[case::a_glob(Some("log*"), Some(vec!["logs-app"]))]
#[case::a_list(Some("metrics,no*"), Some(vec!["metrics"]))]
#[case::an_index(Some("index"), Some(vec![]))]
#[case::a_missing_name(Some("none"), None)]
fn streams_are_selected_by_name(#[case] names: Option<&str>, #[case] expected: Option<Vec<&str>>) {
    let selected = select(&indices(), names).ok().map(|streams| {
        let names = streams.into_iter().map(|stream| stream.name);
        names.collect::<Vec<_>>()
    });

    let expected = expected.map(|names| names.into_iter().map(str::to_owned).collect());
    assert_eq!(selected, expected);
}

#[rstest]
#[case::the_newest(".ds-logs-app-1000000", false)]
#[case::an_older_one(".ds-logs-app-000002", true)]
#[case::an_index("index", true)]
fn the_write_index_is_not_deleted_or_closed(#[case] name: &str, #[case] allowed: bool) {
    let names = [name.to_owned()];

    assert_eq!(check_deletable(&indices(), &names).is_ok(), allowed);
    assert_eq!(check_closable(&indices(), &names).is_ok(), allowed);
}

#[rstest]
#[case::index(STREAM, Op::Index { conditional: true }, false)]
#[case::create(STREAM, Op::Create, true)]
#[case::change(STREAM, Op::Change, false)]
#[case::index_behind(".ds-logs-app-000001", Op::Index { conditional: false }, false)]
#[case::replace_behind(".ds-logs-app-000001", Op::Index { conditional: true }, true)]
#[case::create_behind(".ds-logs-app-000001", Op::Create, false)]
#[case::change_behind(".ds-logs-app-000001", Op::Change, true)]
fn writes_go_through_the_stream(#[case] target: &str, #[case] op: Op, #[case] allowed: bool) {
    assert_eq!(
        check_write(&backing(STREAM, 1), target, op).is_ok(),
        allowed
    );
    let index = IndexMeta::new("index").unwrap();
    assert!(check_write(&index, "index", op).is_ok());
}

#[rstest]
#[case::one(json!({"event": {"at": 1}}), true)]
#[case::dotted(json!({"event.at": 1}), true)]
#[case::one_in_a_list(json!({"event": [{"at": [1, null]}]}), true)]
#[case::none(json!({"event": {}}), false)]
#[case::null(json!({"event": {"at": null}}), false)]
#[case::two(json!({"event": {"at": [1, 2]}}), false)]
#[case::two_objects(json!({"event": [{"at": 1}, {"at": 2}]}), false)]
fn a_document_has_one_timestamp(#[case] document: Value, #[case] allowed: bool) {
    let mappings = Mappings::parse(&timestamp_mapping("event.at")).unwrap();
    let document = document.as_object().unwrap();

    assert_eq!(
        check_timestamp("event.at", &mappings, document).is_ok(),
        allowed
    );
}

#[test]
fn the_timestamp_is_a_date() {
    let mappings = json!({"properties": {"at": {"type": "long"}}});
    let mappings = Mappings::parse(&mappings).unwrap();
    let document = json!({"at": 1});

    assert!(check_timestamp("at", &mappings, document.as_object().unwrap()).is_err());
}

#[test]
fn names_are_unique() {
    let mut indices = indices();
    check_names(&indices).unwrap();

    let index = IndexMeta::new(STREAM).unwrap();
    indices.insert(index.name.clone(), index);

    let refusal = check_names(&indices).unwrap_err();
    assert_eq!(refusal.kind, ErrorKind::IllegalStateException);
    assert!(check_new(&indices, &backing("metrics", 2)).is_err());
}

#[rstest]
#[case::a_later_number(".ds-metrics-000002", false)]
#[case::a_short_one(".ds-metrics-7", false)]
#[case::no_number(".ds-metrics-x", true)]
#[case::another_stream(".ds-metrics-x-000002", true)]
fn the_names_of_later_backing_indices_are_kept_free(#[case] name: &str, #[case] allowed: bool) {
    let mut indices = indices();
    let index = IndexMeta::new(name).unwrap();
    indices.insert(index.name.clone(), index);

    assert_eq!(check_names(&indices).is_ok(), allowed);
}

#[test]
fn a_backing_index_takes_no_alias() {
    let indices = indices();
    let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();

    check_no_alias(&indices, &names(&["index", "none"])).unwrap();
    let both = names(&[".ds-logs-app-000002", ".ds-logs-app-1000000", "index"]);
    let refusal = check_no_alias(&indices, &both).unwrap_err();

    assert_eq!(refusal.kind, ErrorKind::IllegalArgumentException);
    assert_eq!(
        refusal.reason,
        "The provided expressions [.ds-logs-app-000002, .ds-logs-app-1000000] match a backing index belonging to data \
         stream [logs-app]. Data streams and their backing indices don't support aliases."
    );
}

/// The name fits an index, and with what a backing index adds to it no longer does.
#[test]
fn a_name_too_long_for_its_backing_index_is_refused() {
    let stream = "s".repeat(250);
    name::validate(&stream).unwrap();

    let refusal = validate(&stream).unwrap_err();

    assert_eq!(refusal.kind, ErrorKind::InvalidIndexNameException);
    assert_eq!(refusal.index_uuid.as_deref(), Some("_na_"));
}

/// OpenSearch 3.10.1 passes over the exclusions when it deletes data streams, and deletes those too.
#[rstest]
#[case::name("web", true)]
#[case::wildcard("w*", true)]
#[case::excluded("*,-web", false)]
#[case::excluded_by_a_wildcard("web,*,-w*", false)]
#[case::added_again("*,-w*,web", true)]
#[case::another_excluded("*,-we", true)]
#[case::a_name_with_a_sign("-web,*", true)]
fn a_list_names_a_stream(#[case] expr: &str, #[case] expected: bool) {
    assert_eq!(names_stream(expr, "web"), expected);
}
