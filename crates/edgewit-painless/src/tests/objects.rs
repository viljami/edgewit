//! What a script reads of the objects that Edgewit makes for it: a feature's log, and a monitor with its trigger.

use std::cell::Cell;

use rstest::rstest;

use crate::{
    Script,
    check::Context,
    classes::{
        Library,
        facts::{LOGGING, SUPPLIER},
        watched::{ACTION, ALERT, ALERT_CONTEXT, CTX, MONITOR, TRIGGER},
    },
    run::Limits,
    types::Type,
    value::{Object, Value, equal, show},
};

fn facts(class: &'static str, of: Vec<Value>) -> Value {
    Value::object(Object::Facts(class, of))
}

/// What `script` gives with `given` as its variable `of`, of the type `class`, or why it cannot be read or run.
fn told(library: Library, class: &'static str, given: Value, script: &str) -> String {
    let context = Context {
        library,
        arguments: 1,
        variables: vec![("of", Type::class(class))],
        gives: Type::Def,
    };
    let limits = Limits {
        bytes: 1_000_000,
        stop: &|| Ok(()),
        help: &|_, _| Ok(Value::Null),
        taken: &Cell::default(),
    };
    let value = Script::new(script, &context).and_then(|script| script.run(vec![given], &limits));
    match value {
        Ok(value) => show(&value),
        Err(report) => report.fault.why.unwrap_or_default(),
    }
}

#[test]
fn a_supplier_gives_what_it_has() {
    let supplier = facts(SUPPLIER, vec![Value::text("kept")]);
    assert_eq!(told(None, SUPPLIER, supplier, "of.get()"), "kept");
}

#[rstest]
#[case::asked("of.get(); 1", "[true]")]
#[case::not_asked("1", "[]")]
fn a_log_knows_whether_a_script_asked_for_it(#[case] script: &str, #[case] marks: &str) {
    let asked = Value::list(Vec::new());
    let log = facts(LOGGING, vec![Value::text("log"), asked.clone()]);

    assert_eq!(told(None, LOGGING, log.clone(), script), "1");

    assert_eq!(show(&asked), marks);
    assert_eq!(told(None, LOGGING, log, "of.get()"), "log");
}

#[test]
fn a_search_without_a_log_gives_none() {
    let log = facts(LOGGING, vec![Value::Null]);
    assert_eq!(told(None, LOGGING, log, "of.get()"), "null");
}

/// What the condition of a trigger gets: the monitor "m" and its trigger "t".
fn watched() -> Value {
    let texts = |all: &[&str]| {
        all.iter()
            .map(|text| Value::text(*text))
            .collect::<Vec<_>>()
    };
    let monitor = [
        texts(&["m-id"]),
        vec![Value::Long(7)],
        texts(&["m"]),
        vec![Value::Bool(true)],
    ];
    let actions = Value::list(vec![facts(ACTION, Vec::new())]);
    let trigger = [texts(&["t-id", "t", "1"]), vec![actions]];
    let alert = vec![Value::text("a-id"), Value::Long(3), Value::Bool(false)];
    let of = vec![
        facts(MONITOR, monitor.concat()),
        facts(TRIGGER, trigger.concat()),
        Value::list(texts(&["found"])),
        Value::text("start"),
        Value::text("end"),
        facts(ALERT_CONTEXT, vec![facts(ALERT, alert)]),
        Value::text("wrong"),
    ];
    facts(CTX, of)
}

#[rstest]
#[case::monitor(
    "def m = of.monitor; [m.id, m.version, m.name, m.enabled]",
    "[m-id, 7, m, true]"
)]
#[case::getters("of.getMonitor().getId() + of.getTrigger().getName()", "m-idt")]
#[case::trigger(
    "Trigger t = of.trigger; [t.id, t.name, t.severity, t.actions.size()]",
    "[t-id, t, 1, 1]"
)]
#[case::results("of.results[0]", "found")]
#[case::period("def c = of; c.periodStart + c.periodEnd", "startend")]
#[case::alert(
    "def a = of.alert.alert; [a.id, a.version, a.acknowledged]",
    "[a-id, 3, false]"
)]
#[case::error("def c = of; c.error", "wrong")]
#[case::unknown(
    "of.foo",
    "field [org.opensearch.alerting.script.QueryLevelTriggerExecutionContext, foo] not found"
)]
#[case::unchanged(
    "of.monitor.name = 'x'",
    "Illegal shortcut on field [name] for type [org.opensearch.commons.alerting.model.Monitor]."
)]
fn a_condition_reads_its_monitor(#[case] script: &str, #[case] expected: &str) {
    assert_eq!(told(Some("trigger"), CTX, watched(), script), expected);
}

#[test]
fn only_conditions_have_monitors() {
    let script = "org.opensearch.commons.alerting.model.Monitor m = null; m";
    let other = told(Some("ingest"), CTX, watched(), script);
    assert_eq!(
        other,
        "invalid declaration: cannot resolve type [org.opensearch.commons.alerting.model.Monitor]"
    );
    assert_eq!(told(Some("trigger"), CTX, watched(), script), "null");
}

#[test]
fn a_number_falls_with_its_distance_beyond_the_offset() {
    let fallen = |script| told(Some("score"), "Map", Value::Null, script);
    assert_eq!(fallen("decayNumericLinear(1, 4, 2, 0.5, 7)"), "0.5");
    assert_eq!(fallen("decayNumericLinear(1, 4, 2, 0.5, 2.5)"), "1.0");
}

#[test]
fn bytes_are_equal_when_each_is() {
    let bytes = |of: &[u8]| Value::object(Object::Bytes(of.into()));
    assert!(equal(&bytes(b"ab"), &bytes(b"ab")));
    assert!(!equal(&bytes(b"ab"), &bytes(b"ac")));
}
