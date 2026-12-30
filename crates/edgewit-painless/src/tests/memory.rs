//! The memory of a script is counted before it is taken: what is a thousand times larger than what the script holds
//! is refused before it is made.

use super::{context, deep, within};
use crate::{Script, fault::thrown, run::Limits, value::Value};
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
    let run = |bytes| {
        let limits = Limits {
            bytes,
            stop: &|| Ok(()),
        };
        let script = Script::new(&script, &context()).unwrap();
        let mut params = crate::map::Map::new(crate::map::Kept::Linked);
        let same = &mut |_: &Value, _: &Value| Ok(std::cmp::Ordering::Equal);
        let text = Value::text("a".repeat(1000));
        params.put(Value::text("s"), text, same).unwrap();
        let params = Value::map(crate::value::MapKind::Linked, params);
        script
            .run(vec![params], &limits)
            .map(|value| value.as_int())
    };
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
    };
    let text = format!(
        "return String.format('{}', new def[] {{1}})",
        "%1$s".repeat(1000)
    );
    let script = Script::new(&text, &context()).unwrap();
    let report = script.run(vec![Value::Null], &limits).unwrap_err();
    assert_eq!(report.fault.class, "TaskCancelledException");
}
