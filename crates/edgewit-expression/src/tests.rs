use std::cell::Cell;

use rstest::rstest;

use super::*;

mod recorded;
mod refused;

use recorded::FORMULAS;
use refused::WRONG;

/// How far the places are apart in degrees, times 1000.
fn metres((a, b): (f64, f64), (c, d): (f64, f64)) -> f64 {
    ((a - c).abs() + (b - d).abs()) * 1000.0
}

fn read(source: &str) -> Result<Expression, Unread> {
    Expression::new(source, metres)
}

/// What `source` gives when the variables are 1, 2, 3 and so on.
fn told(source: &str) -> f64 {
    let known = |at: usize| Ok::<_, ()>(f64::from(u8::try_from(at + 1).unwrap()));
    read(source).unwrap().run(&known).unwrap()
}

/// Two numbers that differ in their last digits at most, or are both none.
fn is_near(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits()
        || a.is_nan() && b.is_nan()
        || (a - b).abs() <= a.abs() * 4.0 * f64::EPSILON
}

#[test]
fn a_formula_is_reckoned_as_in_java() {
    for (source, expected) in FORMULAS {
        let (told, expected): (f64, f64) = (told(source), expected.parse().unwrap());
        assert!(is_near(told, expected), "{source}: {told}, not {expected}");
    }
}

#[test]
fn what_cannot_be_read_is_told_with_its_place() {
    for (source, why, at, cause) in WRONG {
        let unread = read(source).unwrap_err();
        let found = (unread.why.as_str(), unread.at, unread.cause);
        assert_eq!(found, (*why, *at, *cause), "{source}");
    }
}

#[rstest]
#[case::members("a.b", &["a.b"], "[Member(\"a\"), Member(\"b\")]")]
#[case::key("doc['n'].value", &["doc['n'].value"], "[Member(\"doc\"), Key(\"n\"), Member(\"value\")]")]
#[case::call("doc['n'].min ( )", &["doc['n'].min()"], "[Member(\"doc\"), Key(\"n\"), Method(\"min\")]")]
#[case::double_quotes(r#"doc["it's"]"#, &[r"doc['it\'s']"], "[Member(\"doc\"), Key(\"it's\")]")]
#[case::quoted_quotes(r#"doc["a\"b"]"#, &[r#"doc['a"b']"#], r#"[Member("doc"), Key("a\"b")]"#)]
#[case::backslash(r"doc['\\n']", &[r"doc['\\n']"], r#"[Member("doc"), Key("\\n")]"#)]
#[case::dots_in_a_key("doc['a.b[0]']", &["doc['a.b[0]']"], "[Member(\"doc\"), Key(\"a.b[0]\")]")]
#[case::index("a[12].b", &["a[12].b"], "[Member(\"a\"), Index(\"12\"), Member(\"b\")]")]
#[case::each_once("b + a * b + abs(a)", &["b", "a"], "[Member(\"b\")]")]
#[case::functions_too("abs + abs(1)", &["abs"], "[Member(\"abs\")]")]
fn names_have_parts(#[case] source: &str, #[case] names: &[&str], #[case] parts: &str) {
    let read = read(source).unwrap();
    assert_eq!(read.variables(), names);
    let first = variable::parts(&read.variables()[0]);
    assert_eq!(format!("{first:?}"), parts);
}

#[test]
fn places_have_a_distance() {
    assert!(is_near(told("haversinMeters(1, 2, 3, 5)"), 5000.0));
    assert!(is_near(told("haversin(1, 2, 3, 5)"), 5.0));
}

#[rstest]
#[case::the_chosen("0 ? a : b", 1)]
#[case::the_other("1 ? a : b", 1)]
#[case::both("a && b", 2)]
#[case::one_that_is_enough("a || b", 1)]
fn a_variable_that_nobody_needs_is_not_read(#[case] source: &str, #[case] reads: usize) {
    let count = Cell::new(0);
    let known = |_| {
        count.set(count.get() + 1);
        Ok::<_, ()>(1.0)
    };
    read(source).unwrap().run(&known).unwrap();
    assert_eq!(count.get(), reads);
}

#[test]
fn what_a_variable_says_ends_the_run() {
    let known = |at: usize| if at == 1 { Err("no") } else { Ok(1.0) };
    assert_eq!(read("a + b").unwrap().run(&known), Err("no"));
}

/// The deepest expression of its kind that OpenSearch takes, and what it says of the next one.
#[rstest]
#[case::terms("1+", "1", "", 1023, ">1024", 0)]
#[case::powers("(", "1", ")", 1023, ">1025", 1024)]
#[case::signs("!", "1", "", 1023, ">1025", 1024)]
#[case::calls("abs(", "1", ")", 1023, ">1025", 4096)]
#[case::choices("1?1:", "1", "", 1023, ">1025", 4094)]
fn expressions_are_only_so_deep(
    #[case] open: &str,
    #[case] middle: &str,
    #[case] close: &str,
    #[case] most: usize,
    #[case] limit: &str,
    #[case] at: usize,
) {
    let nested = |count: usize| format!("{}{middle}{}", open.repeat(count), close.repeat(count));
    let read = |count: usize| {
        let source = nested(count);
        // The threads of tests have 2 MB, those of the server 16.
        let deep = std::thread::Builder::new().stack_size(16 << 20);
        let read = deep.spawn(move || read(&source).map(|read| read.variables().len()));
        read.unwrap().join().unwrap()
    };
    assert_eq!(read(most), Ok(0));
    for count in [most + 1, 20_000] {
        let unread = read(count).unwrap_err();
        let source = nested(count);
        let why = format!("Invalid expression '{source}': Nesting level too deep ({limit})");
        assert_eq!((unread.why == why, unread.at), (true, at), "{count}");
    }
}

/// Java's `Math.pow` differs from C's where the power has no end or is no number.
#[rstest]
#[case::one_to_no_number("pow(1, 0/0)", f64::NAN)]
#[case::two_to_no_number("pow(2, 0/0)", f64::NAN)]
#[case::one_without_end("pow(1, 1/0)", f64::NAN)]
#[case::minus_one_without_end("pow(-1, 1/0)", f64::NAN)]
#[case::two_without_end("pow(2, 1/0)", f64::INFINITY)]
#[case::a_half_without_end("pow(0.5, 1/0)", 0.0)]
#[case::one_to_two("pow(1, 2)", 1.0)]
#[case::two_names("a * 10 + b", 12.0)]
#[case::acosh("acosh(3)", 1.762_747_174_039_086)]
#[case::less_than_itself("(1 < 1) + 2 * (2 > 2)", 0.0)]
fn the_edges_of_functions(#[case] source: &str, #[case] expected: f64) {
    assert!(is_near(told(source), expected));
}
