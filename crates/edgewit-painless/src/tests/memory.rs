//! The memory of a script is counted before it is taken: what is a thousand times larger than what the script holds
//! is refused before it is made.

use std::cell::Cell;

use super::{context, deep, within};
use crate::{
    Report, Script,
    fault::thrown,
    run::Limits,
    value::{MapKind, Value},
};
use rstest::rstest;

const TOO_LARGE: &str = "CircuitBreakingException";
/// As much as a script of Edgewit gets.
const BYTES: usize = 64 * 1024 * 1024;

/// A text of 4 MB, which a script makes for 8 MB.
const LARGE: &str = "String s = 'aaaa'; for (int i = 0; i < 20; i++) { s = s + s }";

/// Each of these would take 1 GB to 4 TB.
#[rstest]
#[case::wide_values(
    "StringBuilder b = new StringBuilder(); for (int i = 0; i < 100000; i++) { b.append('%1$99999s') }
     return String.format(b.toString(), new def[] {1}).length()"
)]
#[case::a_repeated_value("return String.format(s.replace('a', '%1$s'), new def[] {s}).length()")]
#[case::replaced("return s.replace('a', s).length()")]
#[case::replaced_nothing("return s.replace('', s).length()")]
#[case::joined("return String.join(s, Arrays.asList(new String[1000000])).length()")]
#[case::joined_parts(
    "def l = []; for (int i = 0; i < 100000; i++) { l.add(s) } return String.join('', l).length()"
)]
#[case::joined_list(
    "def l = []; for (int i = 0; i < 100000; i++) { l.add(s) } return l.join('').length()"
)]
#[case::collected(
    "def l = []; for (int i = 0; i < 100000; i++) { l.add(1) }
     return l.stream().map(x -> 'a').collect(Collectors.joining(s)).length()"
)]
#[case::groups("return /.+/.matcher(s).replaceAll(s.replace('a', '$0')).length()")]
#[case::matches("return /a/.matcher(s).replaceAll(s).length()")]
#[case::by_a_function("return s.replaceAll(/a/, m -> s).length()")]
#[case::upper(
    "def l = []; for (int i = 0; i < 100000; i++) { l.add(s.toUpperCase()) } return l.size()"
)]
#[case::lower(
    "def l = []; for (int i = 0; i < 100000; i++) { l.add(s.toLowerCase()) } return l.size()"
)]
#[case::parts(
    "def l = []; for (int i = 0; i < 100000; i++) { l.add(s.substring(1)) } return l.size()"
)]
#[case::trimmed("def l = []; for (int i = 0; i < 100000; i++) { l.add(s.trim()) } return l.size()")]
#[case::trimmed_by_a_reference(
    "def l = []; for (int i = 0; i < 100000; i++) { l.add(s) }
     return l.stream().map(String::trim).collect(Collectors.toList()).size()"
)]
#[case::trimmed_unknown(
    "def l = []; def t = s; for (int i = 0; i < 100000; i++) { l.add(t.trim()) } return l.size()"
)]
#[case::builders(
    "def b = new StringBuilder(s); def l = []; for (int i = 0; i < 100000; i++) { l.add(b) } return l.toString().length()"
)]
#[case::exceptions(
    "def e = new Exception(s); def l = []; for (int i = 0; i < 100000; i++) { l.add(e) } return l.toString().length()"
)]
#[case::numbers(
    "def n = []; for (int i = 0; i < 10000; i++) { n.add(1) }
     def l = []; for (int i = 0; i < 10000; i++) { l.add(n) } return l.toString().length()"
)]
#[case::one_large_number(
    "def n = BigInteger.ONE.shiftLeft(200000); def l = []; for (int i = 0; i < 100000; i++) { l.add(n) } return l.toString().length()"
)]
#[case::hashed_numbers(
    "def n = []; for (int i = 0; i < 10000; i++) { n.add(1) }
     def l = []; for (int i = 0; i < 10000; i++) { l.add(n) } return l.hashCode()"
)]
#[case::hashed_texts(
    "def l = []; for (int i = 0; i < 100000; i++) { l.add(s) } return l.hashCode()"
)]
#[case::doubled_arrays(
    "def a = new def[] {1}; for (int i = 0; i < 60; i++) { a = new def[] {a, a} } return Arrays.deepToString(a)"
)]
#[case::hashed_arrays(
    "def a = new def[] {1}; for (int i = 0; i < 60; i++) { a = new def[] {a, a} } return Arrays.deepHashCode(a)"
)]
#[case::equal_arrays(
    "def a = new def[] {1}; def b = new def[] {1};
     for (int i = 0; i < 60; i++) { a = new def[] {a, a}; b = new def[] {b, b} } return Arrays.deepEquals(a, b)"
)]
fn what_would_not_fit_is_not_made(#[case] script: &str) {
    let script = format!("{LARGE} {script}");
    deep(move || {
        let fault = within(&script, BYTES).unwrap_err().fault;
        assert_eq!(fault.class, TOO_LARGE, "{:?}", fault.why);
    });
}

#[rstest]
#[case::text("Arrays.deepToString(a)")]
#[case::hash("Arrays.deepHashCode(a)")]
#[case::equal("Arrays.deepEquals(a, b)")]
#[case::equal_objects("Objects.deepEquals(a, b)")]
fn arrays_that_lie_too_deep_in_each_other_are_not_walked(#[case] walk: &str) {
    let script = format!(
        "def a = new def[] {{1}}; def b = new def[] {{1}};
         for (int i = 0; i < 100000; i++) {{ a = new def[] {{a}}; b = new def[] {{b}} }} return {walk}"
    );
    deep(move || {
        let fault = within(&script, BYTES).unwrap_err().fault;
        assert_eq!(fault.class, "StackOverflowError", "{:?}", fault.why);
    });
}

/// What `script` gives, with a text of 1,000 letters as `params.s` and at most `bytes` of memory.
fn with_text(script: &str, bytes: usize) -> Result<Option<i32>, Box<Report>> {
    let limits = Limits {
        bytes,
        stop: &|| Ok(()),
        help: &|_, _| Ok(Value::Null),
        taken: &Cell::default(),
    };
    let script = Script::new(script, &context()).unwrap();
    let params = super::map(vec![("s", Value::text("a".repeat(1000)))]);
    let params = Value::map(MapKind::Linked, params);
    let result = script.run(vec![params], &limits);
    result.map(|value| value.as_int())
}

/// The parts of a text count with the room that each takes in a list, as many as there are.
#[rstest]
#[case::all("params.s.splitOnToken('a').length", 1001, 1001)]
#[case::two("params.s.splitOnToken('a', 2).length", 2, 2)]
#[case::by_a_pattern("/a/.split(params.s).length", 1000, 0)]
fn the_parts_of_a_text_count(#[case] split: &str, #[case] room: usize, #[case] parts: i32) {
    let script = format!("return {split}");
    let bytes = 1000 + room * size_of::<Value>();
    assert_eq!(with_text(&script, bytes).unwrap(), Some(parts));
    let fault = with_text(&script, bytes - 1).unwrap_err().fault;
    assert_eq!(fault.class, TOO_LARGE);
}

/// A pattern of 2,000 bytes takes a hundred times as much once it is read.
#[test]
fn what_is_read_of_a_pattern_counts() {
    let script = format!(
        "return String.format('{}', new def[0]).length()",
        "%n".repeat(1000)
    );
    assert_eq!(with_text(&script, 200_000).unwrap(), Some(1000));
    let fault = with_text(&script, 20_000).unwrap_err().fault;
    assert_eq!(fault.class, TOO_LARGE);
}

/// Each needs three texts of 1,000 bytes: the one it starts with and two others.
#[rstest]
#[case::format("String.format('%1$1000s', new def[] {1})")]
#[case::replaced("s.replace('b', 'b')")]
#[case::joined("String.join('b', [s])")]
#[case::list_joined("[s].join('b')")]
#[case::collected("[s].stream().collect(Collectors.joining('b'))")]
#[case::matched("/b/.matcher(s).replaceAll('b')")]
#[case::upper("s.toUpperCase()")]
#[case::part("s.substring(0)")]
fn a_text_counts_once(#[case] text: &str) {
    let script =
        format!("def s = params.s; def one = {text}; def two = {text}; return two.length()");
    let run = |bytes| with_text(&script, bytes);
    assert_eq!(run(2400).unwrap(), Some(1000));
    assert_eq!(run(1999).unwrap_err().fault.class, TOO_LARGE);
}

/// A step may be long: what stops a script is asked often enough.
#[test]
fn a_format_stops_when_it_is_told_to() {
    let asked = std::cell::Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        if asked.get() < 3 {
            Ok(())
        } else {
            Err(thrown("TaskCancelledException", "cancelled"))
        }
    };
    let limits = Limits {
        bytes: BYTES,
        stop: &stop,
        help: &|_, _| Ok(Value::Null),
        taken: &Cell::default(),
    };
    let text = format!(
        "return String.format('{}', new def[] {{1}})",
        "%1$s".repeat(1000)
    );
    let script = Script::new(&text, &context()).unwrap();
    let report = script.run(vec![Value::Null], &limits).unwrap_err();
    assert_eq!(report.fault.class, "TaskCancelledException");
}
