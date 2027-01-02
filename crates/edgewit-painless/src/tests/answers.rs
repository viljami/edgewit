//! Scripts with the answers of OpenSearch 3.10.1's `_scripts/painless/_execute`, in `tests/answers/*.txt`: a script,
//! and after `=>` what it gave as a text, or its error with its place and the part of the script around it.
//!
//! A line break in a script or an answer is written as `\n`.

use super::{context, deep, run, run_in};
use crate::{Report, check::Context};
use rstest::rstest;

/// `IllegalArgumentException` as OpenSearch writes it in a response.
fn snake(class: &str) -> String {
    let mut name = String::new();
    for letter in class.chars() {
        if letter.is_uppercase() && !name.is_empty() {
            name.push('_');
        }
        name.extend(letter.to_lowercase());
    }
    name
}

fn described(report: &Report) -> String {
    let kind = if report.is_compile {
        "compile"
    } else {
        "runtime"
    };
    let place = report.position.unwrap();
    let (offset, start, end) = (place.offset, place.start, place.end);
    let why = report.fault.why.as_ref();
    let why = why.map_or_else(String::new, |why| format!(": {why}"));
    let class = snake(report.fault.class);
    format!("{kind} error at {offset} in {start}..{end}, {class}{why}")
}

/// `MovingFunctions` in the script of a `moving_fn`: a call, and what it gave.
#[test]
fn moving_functions_answer_as_in_opensearch() {
    let recorded: Vec<&str> = include_str!("answers/moving.txt").lines().collect();
    let context = Context {
        library: Some("moving-function"),
        ..context()
    };
    for pair in recorded.chunks(2) {
        let script = format!("return MovingFunctions.{}", pair[0]);
        let answer = match run_in(&context, &script, 1_000_000) {
            Ok(answer) => answer,
            Err(report) => {
                let why = report.fault.why.unwrap_or_default();
                format!("{}: {why}", snake(report.fault.class))
            }
        };
        assert_eq!(format!("=> {answer}"), pair[1], "{}", pair[0]);
    }
}

#[rstest]
#[case::library(include_str!("answers/library.txt"))]
#[case::more_of_the_library(include_str!("answers/library2.txt"))]
#[case::times(include_str!("answers/times.txt"))]
#[case::times_and_numbers(include_str!("answers/times2.txt"))]
#[case::language(include_str!("answers/language.txt"))]
#[case::more_of_the_language(include_str!("answers/language2.txt"))]
#[case::numbers(include_str!("answers/numbers.txt"))]
#[case::words(include_str!("answers/words.txt"))]
#[case::patterns(include_str!("answers/patterns.txt"))]
#[case::collections(include_str!("answers/collections.txt"))]
#[case::more_times(include_str!("answers/times3.txt"))]
fn a_script_answers_as_in_opensearch(#[case] recorded: &'static str) {
    deep(move || {
        let lines: Vec<&str> = recorded.lines().collect();
        let mut wrong = Vec::new();
        for pair in lines.chunks(2) {
            let expected = pair[1].strip_prefix("=>").unwrap().trim_start_matches(' ');
            let answer = match run(&pair[0].replace("\\n", "\n")) {
                Ok(answer) => answer,
                Err(report) => described(&report),
            };
            let answer = answer.replace('\n', "\\n");
            if answer != expected {
                wrong.push(format!("{}\n=> {expected}\nbut {answer}", pair[0]));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    });
}

#[rstest]
#[case::compile_short("return 1 / 0", &["return 1 / 0", "       ^---- HERE"])]
#[case::compile_cut(
    "def l = [1, 2, 3, 4, 5, 6, 7]; int x = 'a'; return l.size() + x + 100",
    &["...  3, 4, 5, 6, 7]; int x = 'a'; return l.size() + x  ...", "                             ^---- HERE"]
)]
#[case::a_statement("def x = 0; x = params.a / 0; return x", &["x = params.a / 0; ", "          ^---- HERE"])]
#[case::a_lambda("[1, 2].forEach(x -> x.foo()); return 1", &["x -> x.foo()); ", "      ^---- HERE"])]
#[case::a_try(
    "try { params.n.foo() } catch (IllegalStateException e) { return 1 }",
    &["params.n.foo() } ", "        ^---- HERE"]
)]
fn an_error_shows_the_script_around_it(#[case] script: &str, #[case] stack: &[&str]) {
    assert_eq!(run(script).unwrap_err().stack, stack);
}

#[test]
fn places_are_counted_in_the_letters_of_java() {
    let report = run("def s = '😀'; return s.foo").unwrap_err();
    let place = report.position.unwrap();
    assert_eq!((place.offset, place.start, place.end), (22, 14, 26));
}
