use rstest::rstest;
use serde_json::{Map, Value, json};

use super::{Mark, Parts};

#[rstest]
#[case::between("a <*> b <*IP*>", Mark::Star, "a <token1> b <token2>")]
#[case::alone("<*>", Mark::Star, "<token1>")]
#[case::beside("<*><*>x", Mark::Star, "<token1><token2>x")]
#[case::open("a <*", Mark::Star, "a <*")]
#[case::numbers("a <token7> b", Mark::Number, "a <token1> b")]
#[case::no_number(
    "a <token> <tokenx> <token3>",
    Mark::Number,
    "a <token> <tokenx> <token1>"
)]
#[case::empty("", Mark::Star, "")]
fn the_places_that_vary_are_numbered(
    #[case] pattern: &str,
    #[case] mark: Mark,
    #[case] shown: &str,
) {
    assert_eq!(Parts::read(pattern, mark).numbered(), shown);
}

#[rstest]
#[case::each("a <*> b <*>", "a 1 b 2 3", json!({"<token1>": ["1"], "<token2>": ["2 3"]}))]
#[case::to_the_next_text("<*>, <*>!", "x, y!", json!({"<token1>": ["x"], "<token2>": ["y"]}))]
#[case::other_start("a <*>", "b 1", json!({}))]
#[case::other_end("<*> b <*> c", "1 b 2", json!({"<token1>": ["1"]}))]
#[case::other_middle("<*> b", "1 c", json!({}))]
#[case::two_in_a_row("a <*><*>", "a 12", json!({}))]
fn a_line_gives_what_varies(#[case] pattern: &str, #[case] line: &str, #[case] expected: Value) {
    let mut found = Map::new();
    Parts::read(pattern, Mark::Star).values(line, &mut found);
    assert_eq!(Value::from(found), expected);
}

#[test]
fn several_lines_give_lists() {
    let mut found = Map::new();
    let parts = Parts::read("a <*>", Mark::Star);
    for line in ["a 1", "a 2", "b 3"] {
        parts.values(line, &mut found);
    }
    assert_eq!(Value::from(found), json!({"<token1>": ["1", "2"]}));
}
