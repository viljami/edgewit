//! What a script reads of a word of a text.

use std::cell::Cell;

use rstest::rstest;

use crate::{
    Script,
    check::Context,
    classes::facts::TOKEN,
    run::Limits,
    types::Type,
    value::{Object, Value, class_of, show, weight},
};

/// A word whose letters are "Oak".
fn oak() -> Value {
    Value::object(Object::Letters("Oak".into()))
}

/// What `script` gives for the `token` "Oak", which is at position 4, or why it fails.
fn told(script: &str) -> Result<String, String> {
    let context = Context {
        library: Some("analysis"),
        arguments: 1,
        variables: vec![("token", Type::class(TOKEN))],
        gives: Type::Def,
    };
    let limits = Limits {
        bytes: 1_000_000,
        stop: &|| Ok(()),
        help: &|_, _| Ok(Value::Null),
        taken: &Cell::default(),
    };
    let token = Object::Facts(TOKEN, vec![oak(), Value::Int(4)]);
    let script = Script::new(script, &context).unwrap();
    let given = vec![Value::object(token)];
    let value = script.run(given, &limits);
    value.map(|value| show(&value)).map_err(|report| {
        let fault = report.fault;
        format!("{}: {:?}", fault.class, fault.why)
    })
}

#[rstest]
#[case::position("token.position + 1", "5")]
#[case::letters("token.term", "Oak")]
#[case::length("token.term.length()", "3")]
#[case::one_letter("token.term.charAt(1)", "a")]
#[case::as_text("token.term.toString().toLowerCase()", "oak")]
#[case::of_any_type("def t = token.term; t.length()", "3")]
fn a_script_reads_a_word(#[case] script: &str, #[case] expected: &str) {
    assert_eq!(told(script), Ok(expected.to_owned()));
}

#[test]
fn the_letters_of_a_word_have_their_class_and_weight() {
    let class = "org.apache.lucene.analysis.tokenattributes.PackedTokenAttributeImpl";
    assert_eq!(class_of(&oak()), class);
    let empty = Value::object(Object::Letters("".into()));
    assert_eq!(weight(&[oak()]).bytes, weight(&[empty]).bytes + 3);
}
