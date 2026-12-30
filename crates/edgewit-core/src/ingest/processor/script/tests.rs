//! Scripts in pipelines, against what OpenSearch 3.10.1 does.

use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use super::super::{
    Env, Flow, Status, parse_list, run_all,
    tests::{document, run, run_with},
};
use crate::{
    ingest::{Stores, document::Document, store::Pipelines},
    scripts::{Scripts, StoredScript},
};

/// `n` is 1, `t` is a list and `o` an object.
fn source() -> Value {
    json!({"n": 1, "t": ["a"], "o": {"p": 1.5}})
}

/// The source that `script` leaves of [`source`], with only what it changed.
fn left(script: &str) -> Result<Value, String> {
    let mut left = run(&json!({"script": {"source": script}}), &source())?;
    if let (Some(left), Value::Object(before)) = (left.as_object_mut(), source()) {
        left.retain(|name, value| before.get(name) != Some(value));
    }
    Ok(left)
}

#[rstest]
#[case::a_number("ctx.n += 5", json!({"n": 6}))]
#[case::known("ctx.a = ctx._index + ctx._id", json!({"a": "logs1"}))]
#[case::not_what_is_known_of_the_run("ctx.x = ctx._ingest; ctx.y = ctx._source", json!({"x": null, "y": null}))]
#[case::the_fields("ctx.a = ctx.keySet().stream().sorted().collect(Collectors.toList())", json!({"a": ["_id", "_index", "n", "o", "t"]}))]
#[case::a_list("ctx.t.add(ctx.t.size())", json!({"t": ["a", 1]}))]
#[case::digests("ctx.a = 'x'.sha1(); def x = 'x'; ctx.b = x.sha256()", json!({"a": "11f6ad8ec52a2984abaafd7c3b516503785c2072", "b": "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881"}))]
#[case::bytes("ctx.a = Processors.bytes('1kb'); ctx.b = Processors.bytes('-1')", json!({"a": 1024, "b": -1}))]
#[case::cases("ctx.a = Processors.lowercase('ÄB'); ctx.b = Processors.uppercase('ß')", json!({"a": "äb", "b": "SS"}))]
#[case::decoded("ctx.a = Processors.urlDecode('a%20b+c%C3%A4')", json!({"a": "a b cä"}))]
#[case::json("ctx.a = Processors.json('{\"a\":[1,2.5,null]} x'); ctx.b = Processors.json(5); ctx.c = Processors.json(null); ctx.d = Processors.json('')", json!({"a": {"a": [1, 2.5, null]}, "b": 5, "c": null, "d": null}))]
#[case::json_into("ctx.o.j = '{\"r\":[1]}'; Processors.json(ctx.o, 'j')", json!({"o": {"p": 1.5, "j": "{\"r\":[1]}", "r": [1]}}))]
#[case::references("ctx.a = ['1kb', '2b'].stream().map(Processors::bytes).collect(Collectors.toList())", json!({"a": [1024, 2]}))]
#[case::by_its_full_name("ctx.a = org.opensearch.ingest.common.Processors.bytes('1b')", json!({"a": 1}))]
fn a_script_changes_the_document(#[case] script: &str, #[case] changed: Value) {
    assert_eq!(left(script), Ok(changed));
}

#[test]
fn a_script_may_move_or_empty_the_document() {
    let after = |script: &str| run_with(&json!([{"script": script}]), &source(), &[]).unwrap();
    let moved =
        after("ctx._index = 'other'; ctx._id = 5; ctx._routing = 'r'; ctx.t = 0; ctx.o = 0");
    let expected = json!({"_index": "other", "_id": 5, "_routing": "r", "n": 1, "t": 0, "o": 0});
    assert_eq!(moved, Some(expected));
    assert_eq!(after("ctx.clear()"), Some(json!({})));
}

/// The document after the processors `given`, or the error of the first that failed.
fn end(given: &Value) -> Result<Document, crate::error::IndexError> {
    let processors = parse_list(given, "processors", &Stores::default())?;
    let mut doc = document(&source());
    let done = run_all(&processors, &[], &mut doc, &mut Env::new(&|_| None));
    assert_eq!(done.map_err(|failure| failure.error)?, Flow::Continue);
    Ok(doc)
}

#[rstest]
#[case::throws("throw new RuntimeException('x')", "x")]
#[case::bad_size(
    "Processors.bytes('zz')",
    "failed to parse setting [Ingest Field] with value [zz] as a size in bytes: unit is missing or unrecognized"
)]
#[case::no_size(
    "Processors.bytes(null)",
    "Cannot invoke \"org.opensearch.core.common.unit.ByteSizeValue.getBytes()\" because the return value of \"org.opensearch.core.common.unit.ByteSizeValue.parseBytesSizeValue(String, org.opensearch.core.common.unit.ByteSizeValue, String)\" is null"
)]
#[case::no_text(
    "Processors.lowercase(null)",
    "Cannot invoke \"String.toLowerCase(java.util.Locale)\" because \"value\" is null"
)]
#[case::no_upper(
    "Processors.uppercase(null)",
    "Cannot invoke \"String.toUpperCase(java.util.Locale)\" because \"value\" is null"
)]
#[case::no_url(
    "Processors.urlDecode(null)",
    "Cannot invoke \"String.length()\" because \"s\" is null"
)]
#[case::bad_url(
    "Processors.urlDecode('a%zz')",
    "URLDecoder: Illegal hex characters in escape (%) pattern - not a hexadecimal digit: \"z\" = 122"
)]
#[case::bad_second(
    "Processors.urlDecode('%1g')",
    "URLDecoder: Illegal hex characters in escape (%) pattern - not a hexadecimal digit: \"g\" = 103"
)]
#[case::short_url(
    "Processors.urlDecode('%')",
    "URLDecoder: Incomplete trailing escape (%) pattern"
)]
#[case::no_object(
    "Processors.json(ctx, 'zz')",
    "cannot add non-map fields to root of document"
)]
#[case::itself(
    "ctx.a = ctx",
    "Iterable object is self-referencing itself (ingest script)"
)]
#[case::a_letter(
    "ctx.a = (char)65",
    "cannot write xcontent for unknown value of type class java.lang.Character"
)]
fn a_script_that_fails_leaves_the_document(#[case] script: &str, #[case] reason: &str) {
    let given = json!([{"script": {"source": format!("ctx.n = 9; {script}")}}]);
    let error = end(&given).unwrap_err();
    assert_eq!(error.root().reason, reason);
    let mut ignored = given;
    ignored[0]["script"]["ignore_failure"] = true.into();
    assert_eq!(end(&ignored), Ok(document(&source())));
}

#[rstest]
#[case::holds(json!("ctx.n == 1"), true)]
#[case::does_not(json!("ctx.n == 2"), false)]
#[case::nothing_there(json!("ctx.zz?.y == 2"), false)]
#[case::says_nothing(json!("int x = 1;"), false)]
#[case::lists(json!("ctx.t.contains('a') && ctx.t.size() == 1 && ctx.t[0] == 'a'"), true)]
#[case::known(json!("ctx.containsKey('_index') && !ctx.containsKey('_ingest')"), true)]
#[case::walks(json!("for (def e : ctx.entrySet()) { if (e.getKey() == 'n') { return e.getValue() == 1 } } return false"), true)]
#[case::params(json!({"source": "ctx.n > params.min", "params": {"min": 0}}), true)]
#[case::none(json!(null), true)]
fn a_processor_runs_if_its_condition_holds(#[case] condition: Value, #[case] runs: bool) {
    let set = json!({"set": {"field": "y", "value": 1, "if": condition}});
    let y = run(&set, &source()).unwrap().get("y").cloned();
    assert_eq!(y, runs.then(|| json!(1)));
}

#[rstest]
#[case::nothing(
    "ctx.zz.y == 2",
    "null_pointer_exception",
    "Cannot invoke \"Object.getClass()\" because \"callArgs[0]\" is null"
)]
#[case::no_boolean("ctx.n", "class_cast_exception", "cannot cast def [int] to boolean")]
#[case::writes(
    "ctx.n = 5; return true",
    "unsupported_operation_exception",
    "Mutating ingest documents in conditionals is not supported"
)]
#[case::adds(
    "ctx.t.add('a'); return true",
    "unsupported_operation_exception",
    "Mutating ingest documents in conditionals is not supported"
)]
#[case::writes_deeper(
    "ctx.o.put('a', 1); return true",
    "unsupported_operation_exception",
    "Mutating ingest documents in conditionals is not supported"
)]
#[case::removes(
    "ctx.remove('n'); return true",
    "unsupported_operation_exception",
    "Mutating ingest documents in conditionals is not supported"
)]
#[case::digest(
    "ctx.t[0].sha1() == ''",
    "illegal_argument_exception",
    "dynamic method [java.lang.String, sha1/0] not found"
)]
fn a_condition_that_fails_is_not_handled_by_its_processor(
    #[case] condition: &str,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let handler = json!([{"set": {"field": "e", "value": "x"}}]);
    let set = json!([{"set": {"field": "y", "value": 1, "if": condition, "ignore_failure": true, "on_failure": handler}}]);
    let error = end(&set).unwrap_err();
    let root = error.root();
    assert_eq!((root.kind.as_str(), root.reason.as_str()), (kind, reason));
}

#[rstest]
#[case::of_a_condition(json!({"set": {"field": "y", "value": 1, "tag": "t", "if": "ctx.zz.y == 2"}}), "Cannot invoke \"Object.getClass()\" because \"callArgs[0]\" is null|conditional|t")]
#[case::of_a_script(json!({"script": {"tag": "t", "source": "ctx.n = 3; throw new RuntimeException('no')"}}), "no|script|t")]
fn the_pipeline_handles_a_failure(#[case] processor: Value, #[case] shown: &str) {
    let what = "{{{_ingest.on_failure_message}}}|{{{_ingest.on_failure_processor_type}}}|{{{_ingest.on_failure_processor_tag}}}";
    let stores = Stores::default();
    let processors = parse_list(&json!([processor]), "processors", &stores).unwrap();
    let handlers = json!([{"set": {"field": "e", "value": what}}]);
    let handlers = parse_list(&handlers, "on_failure", &stores).unwrap();
    let mut doc = document(&source());
    run_all(&processors, &handlers, &mut doc, &mut Env::new(&|_| None)).unwrap();
    assert_eq!(doc.ctx().get("e"), Some(&json!(shown)));
    assert_eq!(doc.ctx().get("n"), Some(&json!(1)));
}

const NO_SOURCE: &str =
    "must specify either [source] for an inline script or [id] for a stored script";

#[rstest]
#[case::compile(json!({"script": {"source": "ctx.q = ", "tag": "abc"}}), "script_exception", "compile error", "script")]
#[case::gives(json!({"script": "return 5"}), "script_exception", "compile error", "script")]
#[case::condition(json!({"set": {"field": "y", "value": 1, "if": "5"}}), "script_exception", "compile error", "set")]
#[case::empty_condition(json!({"set": {"field": "y", "value": 1, "if": ""}}), "script_exception", "compile error", "set")]
#[case::no_processors_in_conditions(json!({"set": {"field": "y", "value": 1, "if": "Processors.bytes('1b') == 1"}}), "script_exception", "compile error", "set")]
#[case::a_number(json!({"set": {"field": "y", "value": 1, "if": 5}}), "parse_exception", "[script] property isn't a map or string, but of type [java.lang.Integer]", "conditional")]
#[case::missing(json!({"script": {"id": "nope"}}), "resource_not_found_exception", "unable to find script [nope] in cluster state", "script")]
#[case::language(json!({"script": {"source": "1", "lang": "zz"}}), "exception", "java.lang.IllegalArgumentException: script_lang not supported [zz]", "script")]
#[case::unknown(json!({"script": {"source": "1", "zz": 1}}), "exception", "org.opensearch.core.xcontent.XContentParseException: [1:15] [script] unknown field [zz]", "script")]
#[case::bad_params(json!({"script": {"source": "1", "params": 5}}), "exception", "org.opensearch.core.xcontent.XContentParseException: [1:11] [script] params doesn't support values of type: VALUE_NUMBER", "script")]
fn what_cannot_be_read_is_refused(
    #[case] processor: Value,
    #[case] kind: &str,
    #[case] reason: &str,
    #[case] of: &str,
) {
    let error = parse_list(&json!([processor]), "processors", &Stores::default()).unwrap_err();
    assert_eq!((error.kind.as_str(), error.reason.as_str()), (kind, reason));
    let metadata = &error.detail.as_ref().unwrap().metadata;
    assert!(
        metadata
            .iter()
            .any(|(name, value)| *name == "processor_type" && value == of),
        "{metadata:?}"
    );
}

#[test]
fn a_script_without_a_source_and_another_language_are_refused() {
    let refused = |script: Value| {
        let list = json!([{ "script": script }]);
        parse_list(&list, "processors", &Stores::default())
            .unwrap_err()
            .reason
    };
    assert_eq!(
        refused(json!({})),
        format!("java.lang.IllegalArgumentException: {NO_SOURCE}")
    );
    let mustache = refused(json!({"source": "1", "lang": "mustache"}));
    assert_eq!(
        mustache,
        "mustache engine does not know how to handle context [ingest]"
    );
}

#[test]
fn an_empty_condition_is_said_to_have_one_argument() {
    let given = json!([{"set": {"field": "y", "value": 1, "if": ""}}]);
    let error = parse_list(&given, "processors", &Stores::default()).unwrap_err();
    let why = "invalid function definition: found no statements for function [execute] with [1] parameters";
    assert_eq!(error.root().reason, why);
}

#[test]
fn a_stored_script_is_looked_up_for_each_document() {
    let dir = tempfile::tempdir().unwrap();
    let scripts = Arc::new(Scripts::new(dir.path()));
    let store = |source: &str| {
        let body = json!({"script": {"lang": "painless", "source": source}}).to_string();
        scripts
            .put("s", StoredScript::parse("s", body.as_bytes()).unwrap())
            .unwrap();
    };
    store("ctx.n += params.b");
    let pipelines = Pipelines::default();
    pipelines.use_scripts(&scripts);
    let given = json!({"processors": [{"script": {"id": "s", "params": {"b": 2}}}]});
    let pipeline = pipelines.parse("p", &given).unwrap();
    let n = || {
        let mut doc = document(&source());
        let done = pipeline.run("p", &mut doc, &mut Env::new(&|_| None));
        done.map(|_| doc.ctx()["n"].clone())
    };
    assert_eq!(n(), Ok(json!(3)));
    store("ctx.n = params.b * 5");
    assert_eq!(n(), Ok(json!(10)));
    scripts.delete("s").unwrap();
    assert_eq!(
        n().unwrap_err().reason,
        "unable to find script [s] in cluster state"
    );
}

#[test]
fn a_trace_tells_of_conditions() {
    let given = json!([
        {"set": {"field": "y", "value": 1, "if": "ctx.n > 1"}},
        {"set": {"field": "y", "value": 1, "if": "ctx.n < 2"}},
        {"set": {"field": "y", "value": 1, "if": "ctx.zz.a"}}
    ]);
    let processors = parse_list(&given, "processors", &Stores::default()).unwrap();
    let lookup = |_: &str| None;
    let mut env = Env::new(&lookup);
    env.trace = Some(Vec::new());
    let failed = run_all(&processors, &[], &mut document(&source()), &mut env).unwrap_err();
    assert_eq!(failed.kind, "conditional");
    assert_eq!(env.aborted, Some(failed.error));
    let told: Vec<_> = env
        .trace
        .unwrap()
        .into_iter()
        .map(|of| (of.status, of.condition, of.doc.is_some()))
        .collect();
    let skipped = (
        Status::Skipped,
        Some(("ctx.n > 1".to_owned(), false)),
        false,
    );
    let ran = (Status::Success, Some(("ctx.n < 2".to_owned(), true)), true);
    assert_eq!(told, [skipped, ran]);
}
