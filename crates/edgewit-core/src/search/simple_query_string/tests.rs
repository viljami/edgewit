//! How deep a simple query string nests. What its operators mean is compared with OpenSearch by the compat tests.

use rstest::rstest;

use super::{
    super::query_string::syntax::Operator,
    flags::Flags,
    syntax::{MAX_DEPTH, parse},
};

/// `count` words with `+` and `|` between them in turn, each change of operator a level.
fn alternating(count: usize) -> String {
    let words: Vec<String> = (0..count)
        .map(|n| format!("w{n} {}", if n % 2 == 0 { "+" } else { "|" }))
        .collect();
    words.join(" ") + " last"
}

fn groups(count: usize) -> String {
    "(".repeat(count) + "word" + &")".repeat(count)
}

#[rstest]
#[case::groups(groups(MAX_DEPTH), true)]
#[case::too_many_groups(groups(MAX_DEPTH + 1), false)]
#[case::changes_of_operator(alternating(MAX_DEPTH), true)]
#[case::too_many_changes_of_operator(alternating(MAX_DEPTH + 1), false)]
#[case::unclosed_groups("(".repeat(200_000), true)]
#[case::one_operator("word + ".repeat(200_000), true)]
fn clauses_nest_up_to_a_limit(#[case] text: String, #[case] parses: bool) {
    let clauses = parse(&text, Operator::Or, Flags::ALL, &|_, _| false);
    assert_eq!(clauses.is_ok(), parses);
}

#[test]
fn a_phrase_is_read_to_its_closing_quote() {
    let whole = parse("\"a b\"", Operator::Or, Flags::ALL, &|_, _| false).unwrap();
    let first = parse("\"a b\" \"c", Operator::Or, Flags::ALL, &|_, _| false).unwrap();
    assert_eq!((whole.len(), first.len()), (1, 2));
}
