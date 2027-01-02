//! Scripts between a request and the language: values in and out, limits, and what is kept. The compat tests
//! (`script_*.rs`) have what each request answers.

use std::{sync::Arc, time::Duration};

use rstest::rstest;
use serde_json::{Value as Json, json};

mod zones;

use super::*;
use crate::{
    error::{ErrorKind, Thrown},
    stop,
};

/// What the script `source` gives with `params`, as JSON.
fn result(source: &str, params: &Json) -> Result<Json, IndexError> {
    let script = compile(For::Test, source)?;
    let given = vec![fixed(&params.to_string())?];
    left(&run(&script, source, given)?)
}

/// [`result`] with the stack of a thread of the server: tests have an eighth of it.
fn deep_result(source: &str) -> Result<Json, IndexError> {
    let run = || result(source, &json!({}));
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(16 << 20);
        thread.spawn_scoped(scope, run).unwrap().join().unwrap()
    })
}

fn caused_by(error: &IndexError) -> Option<IndexError> {
    error.detail.as_ref()?.caused_by.clone()
}

#[rstest]
#[case::whole("params.a", json!({"a": 5}), json!(5))]
#[case::long("params.a + 1", json!({"a": 5_000_000_000_i64}), json!(5_000_000_001_i64))]
#[case::beyond_a_long("params.a", json!({"a": 18_446_744_073_709_551_615_u64}), json!(18_446_744_073_709_551_615_u64))]
#[case::decimal("params.a * 2", json!({"a": 1.25}), json!(2.5))]
#[case::float("0.1f", json!({}), json!(0.1))]
#[case::nothing("params.a", json!({"a": null}), json!(null))]
#[case::nested("params.a[1].b", json!({"a": [1, {"b": [true]}]}), json!([true]))]
#[case::map("['b': 1, 'a': params]", json!({"x": "y"}), json!({"a": {"x": "y"}, "b": 1}))]
#[case::set("new HashSet([1])", json!({}), json!([1]))]
#[case::no_number("0.0 / 0", json!({}), json!("NaN"))]
#[case::endless("1.0 / 0", json!({}), json!("Infinity"))]
#[case::endless_below("-1.0 / 0", json!({}), json!("-Infinity"))]
fn values_go_in_and_out(#[case] source: &str, #[case] params: Json, #[case] expected: Json) {
    assert_eq!(result(source, &params).unwrap(), expected);
}

#[rstest]
#[case::character(
    "(char)65",
    "cannot write xcontent for unknown value of type class java.lang.Character"
)]
#[case::no_name("[null: 1]", "Field name cannot be null")]
#[case::holds_itself(
    "def l = ['a': 1]; def m = ['l': l]; l.m = m; l",
    "Iterable object is self-referencing itself"
)]
#[case::deep(
    "def l = []; for (int i = 0; i < 600; ++i) { l = [l] } l",
    "a script may not leave more than [500] objects in each other"
)]
#[case::many(
    "def l = [1]; for (int i = 0; i < 30; ++i) { l = [l, l] } l",
    "a script may not leave more than [10000000] values"
)]
#[case::one_text_often(
    "def s = 'aaaa'; for (int i = 0; i < 18; ++i) { s = s + s } def l = []; for (int i = 0; i < 100000; ++i) { l.add(s) } l",
    "a script may not leave more than [200000000] bytes"
)]
#[case::one_name_often(
    "def s = 'aaaa'; for (int i = 0; i < 18; ++i) { s = s + s } def m = [(s): 1]; def l = []; for (int i = 0; i < 100000; ++i) { l.add(m) } l",
    "a script may not leave more than [200000000] bytes"
)]
fn what_no_document_can_have_is_refused(#[case] source: &str, #[case] reason: &str) {
    let error = deep_result(source).unwrap_err();
    assert_eq!(error.reason, reason);
}

/// What an error calls the script `source`.
fn told(source: &str) -> String {
    let error = result(source, &json!({})).unwrap_err();
    let named = error.metadata().iter().find(|(key, _)| *key == "script");
    named.unwrap().1.clone()
}

#[rstest]
#[case::whole(256, 0)]
#[case::cut(257, 1)]
fn a_runtime_error_has_256_letters_of_a_script(#[case] length: usize, #[case] cut: usize) {
    let source = format!("{:length$}", "throw new Exception('x');");
    let dots = " ...".repeat(cut);
    assert_eq!(told(&source), format!("{}{dots}", &source[..256]));
    let unread = format!("{source}zz(");
    assert_eq!(told(&unread), unread);
}

#[test]
fn a_runtime_error_has_the_first_line_of_a_script() {
    let source = "int a = 1;\nthrow new Exception('x')";
    assert_eq!(told(source), "int a = 1; ...");
}

#[test]
fn a_script_is_read_once() {
    let first = compile(For::Test, "int x = 41").unwrap();
    assert!(Arc::ptr_eq(
        &first,
        &compile(For::Test, "int x = 41").unwrap()
    ));
    assert!(!Arc::ptr_eq(
        &first,
        &compile(For::Update, "int x = 41").unwrap()
    ));
    for n in 0..=KEPT {
        compile(For::Test, &format!("{n} + 0")).unwrap();
    }
    assert!(ready().len() <= KEPT);
    assert!(!Arc::ptr_eq(
        &first,
        &compile(For::Test, "int x = 41").unwrap()
    ));
}

#[test]
fn a_script_ends_with_its_request() {
    let source = "int f(int n) { n < 2 ? n : f(n - 1) + f(n - 2) } while (true) { f(12) }";
    let work = || result(source, &json!({}));
    let (done, _) = stop::within(Some(Duration::from_millis(50)), work);
    let error = done.unwrap_err();
    assert_eq!(error.reason, "runtime error");
    let cause = caused_by(&error).unwrap();
    assert_eq!(
        cause.kind,
        ErrorKind::Thrown(Thrown::of("TaskCancelledException"))
    );
}

#[test]
fn a_script_may_take_64_mb() {
    let source = "String s = 'abcdefgh'; while (true) { s += s }";
    let error = result(source, &json!({})).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ScriptException);
    assert!(!caused_by(&error).unwrap().reason.is_empty());
}

#[test]
fn a_context_has_its_own_variables() {
    assert!(compile(For::Update, "ctx.a = 1").is_ok());
    assert!(compile(For::Test, "ctx.a = 1").is_err());
    for context in For::ALL {
        assert_eq!(For::named(context.name()), Some(context));
    }
    assert_eq!(For::named("zz"), None);
}

/// What the script `source` makes of a document found with a query.
fn changed(source: &str) -> Result<(Changed, Moved), IndexError> {
    let script = node(&json!(source).to_string()).unwrap();
    let hit = Hit {
        index: "from",
        id: "1",
        routing: Some("r"),
        version: Some(3),
        source: r#"{"n":1}"#,
    };
    change(&read_loosely(&script).unwrap().unwrap(), &hit)
}

#[rstest]
#[case::nothing("ctx._source.n = 2", Moved::default())]
#[case::the_same("ctx._version = 3L; ctx._index = 'fr' + 'om'", Moved::default())]
#[case::index("ctx._index = 'to'", Moved { index: Some(Some("to".to_owned())), ..Moved::default() })]
#[case::number("ctx._id = 7", Moved { id: Some(Some("7".to_owned())), ..Moved::default() })]
#[case::no_id("ctx.remove('_id')", Moved { id: Some(None), ..Moved::default() })]
#[case::routing("ctx._routing = null", Moved { routing: Some(None), ..Moved::default() })]
#[case::another_kind_of_number("ctx._version = 3", Moved { version: Some(Some(3)), ..Moved::default() })]
#[case::version("ctx._version = 4", Moved { version: Some(Some(4)), ..Moved::default() })]
#[case::whole_version("ctx._version = 4.0", Moved { version: Some(Some(4)), ..Moved::default() })]
#[case::no_version("ctx._version = null", Moved { version: Some(None), ..Moved::default() })]
fn what_a_script_moves_is_known(#[case] source: &str, #[case] expected: Moved) {
    let (_, moved) = changed(source).unwrap();
    assert_eq!(moved, expected);
    assert_eq!(moved.nowhere().is_ok(), expected == Moved::default());
}

#[test]
fn a_script_leaves_deletes_or_writes_a_document() {
    let made = |source| changed(source).unwrap().0;
    assert!(matches!(made("ctx.op = 'noop'"), Changed::Nothing));
    assert!(matches!(made("ctx.op = 'Delete'"), Changed::Deleted));
    assert!(matches!(made("ctx._source = null"), Changed::Written(None)));
    let Changed::Written(Some(document)) = made("ctx._source.n++") else {
        panic!("it is written");
    };
    assert_eq!(Json::from(document), json!({"n": 2}));
}

/// `_scripts/painless/_execute` on a document: OpenSearch 3.10.1 gives a script the score of the query, if it reads one.
#[rstest]
#[case::score("_score * 2", json!({"term": {"n": {"value": 3, "boost": 5}}}), json!(10.0))]
#[case::value("doc['n'].value", json!({"match_all": {}}), json!(3.0))]
fn a_script_is_tried_with_the_score_of_a_document(
    #[case] source: &str,
    #[case] query: Json,
    #[case] expected: Json,
) {
    let mut meta = crate::catalog::IndexMeta::new("i").unwrap();
    let mappings = json!({"properties": {"n": {"type": "long"}}});
    meta.mappings = crate::mapping::Mappings::parse(&mappings).unwrap();
    let setup = json!({"index": "i", "document": {"n": 3}, "query": query});
    let body = json!({"script": {"source": source}, "context": "score", "context_setup": setup});
    let execute::Trial::On { script, sample, .. } = execute::trial(&body.to_string()).unwrap()
    else {
        panic!("a script with a document");
    };
    assert_eq!(execute::on(&meta, &script, &sample), Ok(expected));
}
