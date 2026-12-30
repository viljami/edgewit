//! What a script reads of the objects that Edgewit makes for it: a feature's log, and a monitor with its trigger.

use std::cell::Cell;

use rstest::rstest;

use crate::{
    Script,
    check::Context,
    classes::{
        Library,
        facts::{LOGGING, SUPPLIER},
    },
    run::Limits,
    types::Type,
    value::{Object, Value, show},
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
