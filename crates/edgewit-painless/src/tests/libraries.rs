//! What only the scripts of one context have.

use std::cell::Cell;

use rstest::rstest;

use super::{context, params};
use crate::{
    Report, Script,
    check::Context,
    classes::{Library, shown},
    fault::thrown,
    map::{Kept, Map},
    run::Limits,
    types::Type,
    value::{MapKind, Value, compare, show},
};

/// Runs `script` for `library`, whose methods show their name and what they were given; `json` makes a map of the text `map`, and `fail`
/// is a text that none of them takes.
fn run(script: &str, library: Library) -> Result<String, Box<Report>> {
    let limits = Limits {
        taken: &Cell::default(),
        bytes: 10_000,
        stop: &|| Ok(()),
        help: &|name, of| {
            let given: Vec<String> = of.iter().map(show).collect();
            let given = given.join(",");
            match (name, given.as_str()) {
                (_, "fail") => Err(thrown("IllegalStateException", "no")),
                ("bytes", _) => Ok(Value::Long(7)),
                ("json", "map") => {
                    let mut map = Map::new(Kept::Hashed);
                    map.put(Value::text("k"), Value::Int(1), &mut compare)?;
                    Ok(Value::map(MapKind::Linked, map))
                }
                _ => Ok(Value::text(format!("{name}({given})"))),
            }
        },
    };
    let context = Context {
        library,
        ..context()
    };
    let result = Script::new(script, &context)?.run(vec![params()], &limits);
    result.map(|value| show(&value))
}

#[rstest]
#[case::a_text("params.s.sha1()", "sha1(text)")]
#[case::a_known_text("String s = 'a'; s.sha256()", "sha256(a)")]
#[case::a_reference(
    "params.list.stream().map(Processors::json).collect(Collectors.toList())",
    "[json(1), json(2), json(3)]"
)]
#[case::a_reference_of_a_text(
    "['a'].stream().map(String::sha1).collect(Collectors.toList())",
    "[sha1(a)]"
)]
#[case::a_bound_reference("String s = 'a'; Optional.empty().orElseGet(s::sha1)", "sha1(a)")]
#[case::a_number("Processors.bytes('1b') + 1", "8")]
#[case::cases(
    "Processors.lowercase('A') + Processors.uppercase('b')",
    "lowercase(A)uppercase(b)"
)]
#[case::a_url(
    "org.opensearch.ingest.common.Processors.urlDecode('c')",
    "urlDecode(c)"
)]
#[case::into_a_map(
    "Map m = ['a': 'map']; Processors.json(m, 'a'); m.k + ',' + m.a",
    "1,map"
)]
fn a_context_may_have_more(#[case] script: &str, #[case] result: &str) {
    assert_eq!(run(script, Some("ingest")).unwrap(), result);
}

#[rstest]
#[case::a_dynamic_method(
    "params.s.sha1()",
    "dynamic method [java.lang.String, sha1/0] not found"
)]
#[case::a_method("'a'.sha1()", "member method [java.lang.String, sha1/0] not found")]
#[case::a_class("Processors.bytes('1b')", "cannot resolve symbol [Processors]")]
#[case::a_type(
    "Processors p = null; p",
    "invalid declaration: cannot resolve type [Processors]"
)]
#[case::a_reference(
    "['a'].stream().map(String::sha1).collect(Collectors.toList())",
    "function reference [java.lang.String::sha1/1] matching [java.util.function.Function, apply/1] not found"
)]
fn the_others_do_not_have_it(#[case] script: &str, #[case] why: &str) {
    for library in [None, Some("other")] {
        let report = run(script, library).unwrap_err();
        assert_eq!(report.fault.why.as_deref(), Some(why));
    }
}

#[rstest]
#[case::its_own("'fail'.sha1()", "IllegalStateException", "no")]
#[case::no_map(
    "Map m = ['a': 'x']; Processors.json(m, 'a'); 1",
    "IllegalArgumentException",
    "cannot add non-map fields to root of document"
)]
#[case::too_long(
    "String s = '0123456789012345678901234567890123456789'; for (int i = 0; i < 20; i++) { s.sha1() } 1",
    "CircuitBreakingException",
    "[script] Data too large, the script takes more than [10000] bytes"
)]
fn a_method_of_a_context_may_fail(#[case] script: &str, #[case] class: &str, #[case] why: &str) {
    let fault = run(script, Some("ingest")).unwrap_err().fault;
    assert_eq!((fault.class, fault.why.as_deref()), (class, Some(why)));
}

#[test]
fn a_context_shows_its_own_classes() {
    let has = |library: Library| {
        let classes = shown(library);
        let processors = classes
            .iter()
            .any(|class| class.name.ends_with(".Processors"));
        let text = { classes.iter() }.find(|class| class.name == "java.lang.String");
        let digests = text
            .unwrap()
            .members
            .iter()
            .filter(|of| of.name.starts_with("sha"));
        (processors, digests.count())
    };
    assert_eq!(has(Some("ingest")), (true, 2));
    assert_eq!(has(None), (false, 0));
    assert!(!Type::class("Processors").is_in(Some("other")));
}
