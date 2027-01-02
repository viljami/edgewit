//! What stops a script that would take too long, too much memory or too much of the stack; and where Edgewit
//! differs from OpenSearch on purpose.

use std::cell::Cell;

use super::{context, deep, run, within};
use crate::{Script, fault::thrown, run::Limits, value::Value};
use rstest::rstest;

const TOO_DEEP: &str = "StackOverflowError";
const TOO_LARGE: &str = "CircuitBreakingException";
const LOOP: &str = "IllegalArgumentException";

#[rstest]
#[case::terms(&format!("return {}1", "1+".repeat(300)), TOO_DEEP)]
#[case::calls(&format!("return 'a'{}", ".trim()".repeat(300)), TOO_DEEP)]
#[case::brackets(&format!("return {}1{}", "(".repeat(200), ")".repeat(200)), TOO_DEEP)]
#[case::terms_in_brackets(&format!("return {}1{}", "(".repeat(90), ")+1+1+1".repeat(90)), TOO_DEEP)]
#[case::blocks(&format!("{}{}", "if (params.t) {".repeat(200), "}".repeat(200)), TOO_DEEP)]
#[case::lambdas(
    &format!("def l = [1]; {}{}", "l.forEach(x -> ".repeat(60), ")+1+1+1+1+1+1".repeat(60)),
    TOO_DEEP
)]
#[case::a_function_of_itself("int f(int n) { return f(n + 1) } return f(0)", TOO_DEEP)]
#[case::a_lambda_of_itself(
    "def f(def n) { [1].forEach(x -> f(n + 1)); return 1 } return f(0)",
    TOO_DEEP
)]
#[case::orders(
    "Comparator c = Comparator.naturalOrder(); for (int i = 0; i < 9000; i++) { c = c.reversed() } return c.compare(1, 2)",
    TOO_DEEP
)]
#[case::text_of_deep_lists(
    "def l = []; for (int i = 0; i < 900; i++) { l = [l] } return l.toString()",
    TOO_DEEP
)]
#[case::hash_of_deep_lists(
    "def l = []; for (int i = 0; i < 900; i++) { l = [l] } return l.hashCode()",
    TOO_DEEP
)]
#[case::equal_deep_lists(
    "def l = []; def m = []; for (int i = 0; i < 900; i++) { l = [l]; m = [m] } return l == m",
    TOO_DEEP
)]
#[case::text_of_doubled_lists(
    "def l = []; for (int i = 0; i < 60; i++) { l = [l, l] } return l.toString()",
    TOO_LARGE
)]
#[case::hash_of_doubled_lists(
    "def l = []; for (int i = 0; i < 60; i++) { l = [l, l] } return l.hashCode()",
    TOO_LARGE
)]
#[case::a_doubled_text(
    "def s = 'aaaa'; for (int i = 0; i < 60; i++) { s = s + s } return 1",
    TOO_LARGE
)]
#[case::an_array("return new int[2000000000]", TOO_LARGE)]
#[case::arrays("return new int[100000][100000]", TOO_LARGE)]
#[case::a_list_in_itself("def l = []; l.add(l); return 1", LOOP)]
#[case::a_map_in_itself("def m = [:]; m.a = m; return 1", LOOP)]
#[case::by_an_optional("def l = []; l.add(Optional.of(l)); return 1", LOOP)]
#[case::by_an_iterator("def l = []; l.add(l.iterator()); return 1", LOOP)]
#[case::by_an_order(
    "def l = []; TreeMap m = new TreeMap((a, b) -> { l.size(); return a.compareTo(b) }); l.add(m); return 1",
    LOOP
)]
#[case::by_an_entry(
    "def e = new AbstractMap.SimpleEntry('k', 1); e.setValue([e]); return 1",
    LOOP
)]
fn a_script_that_goes_too_far_ends_with_an_error(#[case] script: &str, #[case] class: &str) {
    let (script, class) = (script.to_owned(), class.to_owned());
    deep(move || assert_eq!(run(&script).unwrap_err().fault.class, class));
}

#[rstest]
#[case::terms(&format!("return {}1", "1+".repeat(200)), "201")]
#[case::deep_lists(
    "def l = []; for (int i = 0; i < 900000; i++) { l = [l] } return 1",
    "1"
)]
#[case::deep_orders(
    "Comparator c = Comparator.naturalOrder(); for (int i = 0; i < 90000; i++) { c = c.reversed() } return 1",
    "1"
)]
#[case::doubled_lists(
    "def l = []; for (int i = 0; i < 60; i++) { def m = []; m.add(l); m.add(l); l = m } return l.size()",
    "2"
)]
#[case::brackets_side_by_side(&format!("return {}1", "(1)+".repeat(120)), "121")]
#[case::one_list_twice("def l = [1]; def m = [l, l]; m.add(l); return m", "[[1], [1], [1]]")]
fn a_large_script_runs(#[case] script: &str, #[case] answer: &str) {
    let (script, answer) = (script.to_owned(), answer.to_owned());
    deep(move || assert_eq!(run(&script).unwrap(), answer));
}

#[test]
fn decoded_bytes_count_as_the_values_they_become() {
    let script = format!(
        "Base64.getDecoder().decode('{}'); return 1",
        "A".repeat(4000)
    );
    assert_eq!(within(&script, 20_000).unwrap_err().fault.class, TOO_LARGE);
    assert_eq!(within(&script, 100_000).unwrap(), "1");
}

#[test]
fn a_power_that_takes_too_long_is_refused() {
    let script =
        "BigInteger b = BigInteger.ONE.shiftLeft(20000); return b.modPow(b, b.add(BigInteger.ONE))";
    let fault = run(script).unwrap_err().fault;
    let why = "BigInteger would overflow supported range";
    assert_eq!(fault.why.as_deref(), Some(why));
}

#[test]
fn memory_counts_over_the_whole_run() {
    let script = "def s = 0; for (int i = 0; i < 100; i++) { s += ('x' + i).length() } return s";
    assert_eq!(within(script, 10_000).unwrap(), "290");
    let fault = within(script, 100).unwrap_err().fault;
    let why = "[script] Data too large, the script takes more than [100] bytes";
    assert_eq!(fault.why.as_deref(), Some(why));
}

/// Hexadecimal numbers are part of Painless, but OpenSearch 3.10.1 fails on them with `Illegal tree structure.`.
#[rstest]
#[case("return 0x1F", "31")]
#[case("return 0x1F + 017", "46")]
#[case("return 0xFFFFFFFFFL", "68719476735")]
fn hexadecimal_numbers_can_be_read(#[case] script: &str, #[case] answer: &str) {
    assert_eq!(run(script).unwrap(), answer);
}

#[rstest]
#[case::loops("int i = 0; while (true) { i++; if (i < 0) { return i } }")]
#[case::functions("int f(int n) { return n < 2 ? n : f(n - 1) + f(n - 2) } return f(60)")]
#[case::lambdas(
    "def x = Optional.of(1); while (true) { if (x.map(y -> y).get() == 2) { return 1 } }"
)]
#[case::caught(
    "int f(int n) { try { return n < 2 ? n : f(n - 1) + f(n - 2) } catch (Exception e) { return 1 } } return f(60)"
)]
fn a_script_stops_when_it_is_told_to(#[case] script: &'static str) {
    deep(move || {
        let asked = Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            if asked.get() < 3 {
                Ok(())
            } else {
                Err(thrown("TaskCancelledException", "cancelled"))
            }
        };
        let limits = Limits {
            bytes: 1_000_000,
            stop: &stop,
            help: &|_, _| Ok(Value::Null),
            taken: &Cell::default(),
        };
        let script = Script::new(script, &context()).unwrap();
        let report = script.run(vec![Value::Null], &limits).unwrap_err();
        assert_eq!(report.fault.class, "TaskCancelledException");
        assert_eq!(asked.get(), 3);
    });
}

#[test]
fn a_loop_without_an_end_is_refused_when_it_does_nothing() {
    let script = Script::new("for (;;) { params.a }", &context());
    assert_eq!(script.unwrap_err().fault.class, "IllegalArgumentException");
}

#[test]
fn a_script_knows_which_variables_it_uses() {
    let uses = |script| Script::new(script, &context()).unwrap().uses(0);
    assert!(uses("return params.a"));
    assert!(uses("return [1].stream().map(x -> params.a).count()"));
    assert!(!uses("return 1"));
}
