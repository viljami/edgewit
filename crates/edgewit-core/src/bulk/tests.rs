use std::{path::Path, sync::Arc};

use rstest::rstest;

use super::*;
use crate::{catalog::Catalog, mapping::Mappings, search::source::SourceFilter, shard::Outcome};

fn parse(default_index: Option<&str>, lines: &[&str]) -> Result<Vec<Operation>, IndexError> {
    let mut parser = Parser::new(default_index.map(str::to_owned));
    let mut operations = Vec::new();
    for line in lines {
        operations.extend(parser.line(line)?);
    }
    Ok(operations)
}

fn reason(default_index: Option<&str>, lines: &[&str]) -> (ErrorKind, String) {
    let error = parse(default_index, lines).unwrap_err();
    (error.kind, error.reason)
}

#[test]
fn lines_become_operations_with_the_default_index() {
    let operations = parse(
        Some("logs"),
        &[
            "",
            r#"{"index":{"_id":"1"}}"#,
            r#"{"a":1}"#,
            r#"{"create":{"_index":"other"}}"#,
            "{}",
            r#"{"delete":{"_id":"2"}}"#,
            r#"{"update":{"_id":"3"}}"#,
            r#"{"doc":{"a":2}}"#,
            r#"{"index":{"_id":"dropped"}}"#,
        ],
    )
    .unwrap();
    let summary: Vec<(Action, &str, Option<&str>)> = operations
        .iter()
        .map(|op| (op.action, op.index.as_str(), op.id.as_deref()))
        .collect();
    assert_eq!(
        summary,
        [
            (Action::Index, "logs", Some("1")),
            (Action::Create, "other", None),
            (Action::Delete, "logs", Some("2")),
            (Action::Update, "logs", Some("3")),
        ]
    );
    assert_eq!(
        operations[0].payload,
        Payload::Source(r#"{"a":1}"#.to_owned())
    );
}

#[test]
fn only_the_first_action_of_a_line_counts() {
    let operations = parse(
        Some("logs"),
        &[r#"{"index":{"_id":"1"},"delete":{"_id":"2"}}"#, "{}"],
    )
    .unwrap();
    assert_eq!(operations.len(), 1);
    assert_eq!(operations[0].action, Action::Index);
}

#[rstest]
#[case::array(&["[1]"], "Malformed action/metadata line [1], expected START_OBJECT but found [START_ARRAY]")]
#[case::unknown_action(&[r#"{"bogus":{}}"#], "Malformed action/metadata line [1], expected one of [create, delete, index, update] but found [bogus]")]
#[case::source_after_delete(&[r#"{"delete":{"_id":"1"}}"#, r#"{"title":"a"}"#], "Malformed action/metadata line [2], expected one of [create, delete, index, update] but found [title]")]
#[case::unknown_metadata(&[r#"{"index":{"_id":"1","unknown":1}}"#], "Action/metadata line [1] contains an unknown parameter [unknown]")]
fn malformed_action_lines(#[case] lines: &[&str], #[case] expected: &str) {
    assert_eq!(
        reason(Some("logs"), lines),
        (ErrorKind::IllegalArgumentException, expected.to_owned())
    );
}

#[rstest]
#[case::no_index(None, &[r#"{"index":{}}"#, "{}"], "Validation Failed: 1: index is missing;")]
#[case::update_without_id(Some("logs"), &[r#"{"update":{}}"#, r#"{"doc":{}}"#], "Validation Failed: 1: id is missing;")]
#[case::delete_without_id(Some("logs"), &[r#"{"delete":{}}"#], "Validation Failed: 1: id is missing;")]
#[case::update_without_doc(Some("logs"), &[r#"{"update":{"_id":"1"}}"#, r#"{"upsert":{}}"#], "Validation Failed: 1: script or doc is missing;")]
fn request_level_validation(
    #[case] default_index: Option<&str>,
    #[case] lines: &[&str],
    #[case] expected: &str,
) {
    assert_eq!(
        reason(default_index, lines),
        (
            ErrorKind::ActionRequestValidationException,
            expected.to_owned()
        )
    );
}

#[test]
fn an_action_line_that_is_not_json_is_a_json_parse_error() {
    assert_eq!(
        reason(Some("logs"), &["not json"]).0,
        ErrorKind::JsonParseException
    );
}

fn engine(dir: &Path) -> Engine {
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    let engine = Engine::new(catalog, dir, 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("logs").unwrap();
    meta.mappings = Mappings::parse(
        &serde_json::json!({"dynamic": "strict", "properties": {"n": {"type": "long"}}}),
    )
    .unwrap();
    meta.settings.number_of_replicas = 0;
    engine.catalog().create(meta).unwrap();
    engine
}

#[test]
fn execute_reports_each_item_and_keeps_going() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let operations = parse(
        Some("logs"),
        &[
            r#"{"index":{"_id":"1"}}"#,
            r#"{"n":1}"#,
            r#"{"create":{"_id":"1"}}"#,
            r#"{"n":2}"#,
            r#"{"index":{"_id":"2"}}"#,
            r#"{"extra":1}"#,
            r#"{"index":{"_id":"3"}}"#,
            "",
            r#"{"index":{"_index":"missing","_id":"1"}}"#,
            "{}",
            r#"{"index":{"_index":"_bad","_id":"1"}}"#,
            "{}",
            r#"{"update":{"_id":"1"}}"#,
            r#"{"doc":{"n":1}}"#,
            r#"{"delete":{"_id":"1"}}"#,
        ],
    )
    .unwrap();
    let items = execute(&engine, operations, false, &|_, _| Ok(())).unwrap();
    let summary: Vec<Result<(Outcome, u64), (ErrorKind, String)>> = items
        .iter()
        .map(|item| match &item.result {
            Ok(written) => Ok((written.outcome, written.seq_no)),
            Err(error) => Err((error.kind, error.reason.clone())),
        })
        .collect();
    assert_eq!(
        summary,
        [
            Ok((Outcome::Created, 0)),
            Err((
                ErrorKind::VersionConflictEngineException,
                "[1]: version conflict, document already exists (current version [1])".to_owned()
            )),
            Err((
                ErrorKind::StrictDynamicMappingException,
                "mapping set to strict, dynamic introduction of [extra] within [_doc] is not allowed".to_owned()
            )),
            Err((
                ErrorKind::MapperParsingException,
                "failed to parse, document is empty".to_owned()
            )),
            Err((
                ErrorKind::IndexNotFoundException,
                "no such index [missing]".to_owned()
            )),
            Err((
                ErrorKind::InvalidIndexNameException,
                "Invalid index name [_bad], must not start with '_', '-', or '+'".to_owned()
            )),
            Ok((Outcome::Noop, 0)),
            Ok((Outcome::Deleted, 1)),
        ]
    );
    assert_eq!(items[0].copies, 1);
    assert_eq!(items[4].copies, 0);
    assert_eq!(
        items[5].result.as_ref().unwrap_err().index_uuid.as_deref(),
        Some("_na_")
    );
}

#[test]
fn execute_generates_missing_ids_and_waits_for_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let operations = parse(Some("logs"), &[r#"{"index":{}}"#, r#"{"n":1}"#]).unwrap();
    let items = execute(&engine, operations.clone(), true, &|_, _| Ok(())).unwrap();
    assert_eq!(items[0].id.len(), 20);

    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let unrecovered = Engine::new(catalog, dir.path(), 15 << 20);
    assert_eq!(
        execute(&unrecovered, operations, false, &|_, _| Ok(()))
            .unwrap_err()
            .kind,
        ErrorKind::ClusterBlockException
    );
}

#[test]
fn a_failed_write_to_a_copy_given_away_is_retried_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let meta = engine.catalog().get("logs").unwrap();
    let shard = engine
        .shard_routed(&Arc::new(meta.clone()), "1", None)
        .unwrap();
    let lost = || IndexError::from(std::io::Error::other("Failed to acquire Lockfile"));

    let held = moved_away(&engine, &meta, &shard, lost());
    engine.set_local_shards(Some(std::collections::HashSet::new()));
    let given_away = moved_away(&engine, &meta, &shard, lost());
    let refused = moved_away(&engine, &meta, &shard, IndexError::illegal_argument("bad"));

    assert_eq!(held.kind, ErrorKind::IoException);
    assert_eq!(
        (given_away.kind, given_away.reason.as_str()),
        (
            ErrorKind::UnavailableShardsException,
            "[logs][0] this node no longer holds the primary"
        )
    );
    assert_eq!(refused.kind, ErrorKind::IllegalArgumentException);
}

/// The fields that an update of a bulk shows, when its action line, its body and the URL ask for these.
fn asked(action: &str, body: &str, url: Option<&str>) -> Option<Vec<String>> {
    let source = url.map(|field| SourceFilter {
        includes: vec![field.to_owned()],
        ..SourceFilter::default()
    });
    let mut parser = Parser::new(Some("logs".to_owned())).with_source(source);
    let line = format!(r#"{{"update":{{"_id":"1"{action}}}}}"#);
    assert!(parser.line(&line).unwrap().is_none());
    let line = format!(r#"{{"doc":{{}}{body}}}"#);
    let operation = parser.line(&line).unwrap().unwrap();
    let Payload::Update(request) = operation.payload else {
        panic!("not an update");
    };
    request.source.map(|source| source.includes)
}

#[rstest]
#[case::nowhere("", "", None, None)]
#[case::body("", r#","_source":"b""#, None, Some("b"))]
#[case::url_before_body("", r#","_source":"b""#, Some("u"), Some("u"))]
#[case::action_first(r#","_source":"a""#, r#","_source":"b""#, Some("u"), Some("a"))]
#[case::null_is_nothing(r#","_source":null"#, r#","_source":"b""#, None, Some("b"))]
fn the_action_line_asks_first(
    #[case] action: &str,
    #[case] body: &str,
    #[case] url: Option<&str>,
    #[case] expected: Option<&str>,
) {
    let expected = expected.map(|field| vec![field.to_owned()]);
    assert_eq!(asked(action, body, url), expected);
}

#[test]
fn a_list_is_no_source_of_an_action_line() {
    let (kind, why) = reason(Some("logs"), &[r#"{"update":{"_id":"1","_source":["a"]}}"#]);
    assert_eq!(kind, ErrorKind::IllegalArgumentException);
    assert_eq!(
        why,
        "Malformed action/metadata line [1], expected a simple value for field [_source] but found [START_ARRAY]"
    );
}

/// The conditions of the one operation of an action line `meta`.
fn conditions(action: &str, meta: &str) -> Result<Operation, (ErrorKind, String)> {
    let line = format!(r#"{{"{action}":{{"_id":"1",{meta}}}}}"#);
    let source = if action == "update" {
        r#"{"doc":{}}"#
    } else {
        "{}"
    };
    let mut lines = vec![line.as_str(), source];
    lines.truncate(if action == "delete" { 1 } else { 2 });
    let mut operations =
        parse(Some("stock"), &lines).map_err(|error| (error.kind, error.reason))?;
    Ok(operations.remove(0))
}

#[rstest]
#[case::creates("index", r#""op_type":"create""#, Action::Create)]
#[case::only_that_word("index", r#""op_type":"CREATE""#, Action::Index)]
#[case::null("index", r#""op_type":null"#, Action::Index)]
#[case::create_stays("create", r#""op_type":"index""#, Action::Create)]
#[case::delete_stays("delete", r#""op_type":"create""#, Action::Delete)]
fn an_op_type_makes_an_index_create(
    #[case] action: &str,
    #[case] meta: &str,
    #[case] expected: Action,
) {
    assert_eq!(conditions(action, meta).unwrap().action, expected);
}

#[test]
fn a_version_and_an_alias_are_conditions() {
    let meta = r#""version":"7","version_type":"external_gt","require_alias":"true""#;
    let asked = conditions("index", meta).unwrap().if_match;
    assert_eq!(asked.version.named(), Some((7, "external")));
    assert!(asked.alias_only);
}

#[rstest]
#[case::update(
    "update",
    r#""version":7"#,
    "Update requests do not support versioning. Please use `if_seq_no` and `if_primary_term` instead"
)]
#[case::list(
    "index",
    r#""pipeline":["a"]"#,
    "Malformed action/metadata line [1], expected a simple value for field [pipeline] but found [START_ARRAY]"
)]
#[case::object(
    "index",
    r#""foo":{}"#,
    "Malformed action/metadata line [1], expected a simple value for field [foo] but found [START_OBJECT]"
)]
#[case::no_flag(
    "index",
    r#""require_alias":"x""#,
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::created(
    "create",
    r#""version":7,"version_type":"external""#,
    "Validation Failed: 1: create operations only support internal versioning. use index instead;"
)]
#[case::created_here(
    "create",
    r#""version":7"#,
    "Validation Failed: 1: create operations do not support explicit versions. use index instead;"
)]
#[case::both(
    "index",
    r#""version":7,"version_type":"external","if_seq_no":1,"if_primary_term":1"#,
    "Validation Failed: 1: compare and write operations can not use versioning;"
)]
#[case::no_id(
    "index",
    r#""_id":null,"version":7,"version_type":"external""#,
    "Validation Failed: 1: an id must be provided if version type or value are set;"
)]
#[case::empty_id("delete", r#""_id":"""#, "Validation Failed: 1: id is missing;")]
fn metadata_that_do_not_fit_are_refused(
    #[case] action: &str,
    #[case] meta: &str,
    #[case] reason: &str,
) {
    assert_eq!(conditions(action, meta).unwrap_err().1, reason);
}

/// The request's `require_alias` is for the action lines that give none, and `null` stands for none.
#[rstest]
#[case::given("", true)]
#[case::null(r#","require_alias":null"#, true)]
#[case::said_no(r#","require_alias":false"#, false)]
fn a_line_says_whether_it_needs_an_alias(#[case] meta: &str, #[case] expected: bool) {
    let mut parser = Parser::new(Some("stock".to_owned())).with_alias_only(true);
    let operation = parser.line(&format!(r#"{{"delete":{{"_id":"1"{meta}}}}}"#));
    assert_eq!(operation.unwrap().unwrap().if_match.alias_only, expected);
}

/// A field that one operation adds is there for those after it in the same request, on the same shard.
#[test]
fn a_field_that_a_document_adds_is_indexed_for_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let mut meta = IndexMeta::new("open").unwrap();
    meta.settings.number_of_replicas = 0;
    engine.catalog().create(meta).unwrap();
    let operations = parse(
        Some("open"),
        &[
            r#"{"index":{"_id":"1"}}"#,
            r#"{"n":1}"#,
            r#"{"index":{"_id":"2"}}"#,
            r#"{"n":2,"new":true}"#,
        ],
    );
    let items = execute(&engine, operations.unwrap(), true, &|_, _| Ok(())).unwrap();
    assert!(items.iter().all(|item| item.result.is_ok()));

    let shard = engine
        .shard_for(&engine.index("open").unwrap(), "2")
        .unwrap();
    let searcher = shard.searcher();
    let columns = searcher.segment_reader(0).fast_fields();
    let new = columns.dynamic_column_handles("_fields.new").unwrap();
    assert_eq!(new.len(), 1);
}

/// Every document goes to the shard that its id belongs to, whichever shards came before it in the request.
#[test]
fn documents_of_one_request_go_to_their_own_shards() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let mut meta = IndexMeta::new("two").unwrap();
    meta.settings.number_of_replicas = 0;
    meta.settings.number_of_shards = 2;
    engine.catalog().create(meta).unwrap();
    let ids: Vec<String> = (0..20).map(|id| id.to_string()).collect();
    let lines: Vec<String> = ids
        .iter()
        .flat_map(|id| [format!(r#"{{"index":{{"_id":"{id}"}}}}"#), "{}".to_owned()])
        .collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let operations = parse(Some("two"), &lines).unwrap();
    execute(&engine, operations, true, &|_, _| Ok(())).unwrap();

    let meta = engine.index("two").unwrap();
    let mut used = std::collections::BTreeSet::new();
    for id in &ids {
        let shard = engine.shard_for(&meta, id).unwrap();
        assert!(shard.get(id).unwrap().is_some(), "document {id}");
        used.insert(shard.number());
    }
    assert_eq!(used.len(), 2);
}

/// 150 values in 900 more fields, whether or not the document may add fields to the mapping.
#[rstest]
#[case::may_add_fields(true)]
#[case::may_not(false)]
fn a_document_that_the_mapping_makes_too_large_is_refused(#[case] dynamic: bool) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let targets: Vec<String> = (0..900).map(|n| format!("c{n}")).collect();
    let mapping = serde_json::json!({
        "dynamic": dynamic, "properties": {"a": {"type": "keyword", "copy_to": targets}},
    });
    let mut meta = IndexMeta::new("copies").unwrap();
    meta.mappings = Mappings::parse(&mapping).unwrap();
    meta.settings.number_of_replicas = 0;
    engine.catalog().create(meta).unwrap();
    let source = serde_json::json!({"a": vec!["x"; 150]}).to_string();
    let operations = parse(Some("copies"), &[r#"{"index":{"_id":"1"}}"#, &source]).unwrap();

    let items = execute(&engine, operations, false, &|_, _| Ok(())).unwrap();
    let error = items[0].result.as_ref().err().unwrap();
    assert_eq!(error.kind, ErrorKind::MapperParsingException);
    let copies = "The copy_to, fields, index_phrases and index_prefixes of the mapping make";
    assert!(error.reason.starts_with(copies), "{}", error.reason);
}
