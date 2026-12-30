//! Values that go from one script to another.

use rstest::rstest;
use serde_json::json;

use super::*;
use crate::painless::{For, compile, left, object, run};

/// The value that the script `source` gives.
fn value(source: &str) -> Value {
    let script = compile(For::Test, source).unwrap();
    run(&script, source, vec![object(&[], MapKind::Hash)]).unwrap()
}

fn carried(source: &str) -> Result<Carried, IndexError> {
    Carried::of(&value(source), &|class| format!("no {class}"))
}

/// What a script says of the value of `source` once that has gone to another node: its class, and it as a text.
fn arrived(source: &str) -> String {
    let sent = postcard::to_allocvec(&carried(source).unwrap()).unwrap();
    let carried: Carried = postcard::from_bytes(&sent).unwrap();
    let value = carried.into_value();
    format!(
        "{} {}",
        class_of(&value),
        edgewit_painless::value::show(&value)
    )
}

#[rstest]
#[case::nothing("null")]
#[case::flag("true")]
#[case::byte("(byte)5")]
#[case::short("(short)5")]
#[case::int("5")]
#[case::long("5L")]
#[case::float("0.1f")]
#[case::double("0.1")]
#[case::no_number("0.0 / 0")]
#[case::text("'ä'")]
#[case::list("[1, [2L, 'a']]")]
#[case::map("['b': 1, 'a': [1.5]]")]
#[case::linked("def m = new LinkedHashMap(); m.put('b', 1); m.put('a', 2); m")]
#[case::sorted("def m = new TreeMap(); m.put('b', 1); m.put('a', 2); m")]
#[case::set("new HashSet(['b', 'a'])")]
#[case::sorted_set("def s = new TreeSet(); s.add(3); s.add(1); s")]
#[case::linked_set("new LinkedHashSet([3, 1])")]
#[case::date("ZonedDateTime.parse('2024-02-29T12:00:00.001+02:00')")]
#[case::zone(
    "ZonedDateTime.parse('2024-02-29T12:00:00Z').withZoneSameInstant(ZoneId.of('Europe/Helsinki'))"
)]
#[case::old_date("new Date(5L)")]
#[case::big("BigInteger.valueOf(5L).pow(40)")]
fn a_value_arrives_as_it_was(#[case] source: &str) {
    let value = value(source);
    let expected = format!(
        "{} {}",
        class_of(&value),
        edgewit_painless::value::show(&value)
    );
    assert_eq!(arrived(source), expected);
}

#[rstest]
#[case::ints("new int[] {1, 2}", json!([1, 2]))]
#[case::longs("new long[] {1L}", json!([1]))]
#[case::floats("new float[] {0.5f}", json!([0.5]))]
#[case::doubles("new double[] {0.5}", json!([0.5]))]
#[case::texts("new String[] {'a'}", json!(["a"]))]
#[case::anything("new def[] {1, 'a'}", json!([1, "a"]))]
#[case::bytes("new byte[] {(byte)104, (byte)105}", json!("aGk="))]
#[case::keys("['a': 1].keySet()", json!(["a"]))]
fn collections_arrive(#[case] source: &str, #[case] expected: serde_json::Value) {
    let value = carried(source).unwrap().into_value();
    assert_eq!(left(&value).unwrap(), expected);
}

#[rstest]
#[case::character("(char)65", "no java.lang.Character")]
#[case::builder("new StringBuilder()", "no java.lang.StringBuilder")]
#[case::inside("[[new StringBuilder()]]", "no java.lang.StringBuilder")]
#[case::flags("new boolean[] {true}", "no boolean[]")]
#[case::values("['a': 1].values()", "no java.util.HashMap.Values")]
#[case::null_key(
    "[null: 1]",
    "Cannot invoke \"String.length()\" because \"str\" is null"
)]
#[case::deep(
    "def l = []; for (int i = 0; i < 600; i++) l = [l]; l",
    "a script may not leave more than [500] objects in each other"
)]
fn other_values_are_refused(#[case] source: &str, #[case] expected: &str) {
    // Deep values take more stack than a test has.
    let refused = || carried(source).unwrap_err().reason;
    let reason = std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(16 << 20);
        thread.spawn_scoped(scope, refused).unwrap().join().unwrap()
    });
    assert_eq!(reason, expected);
}

#[test]
fn a_key_that_is_no_text_is_refused() {
    let error = carried("[1: 1]").unwrap_err();
    assert_eq!(error.kind.as_str(), "class_cast_exception");
}
