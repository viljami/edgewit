//! Which part of a list is shown, and where the rest begins.

use rstest::rstest;
use serde_json::{Value, json};

use super::{Page, Params};
use crate::error::OpenSearchError;

fn page(query: &[(&str, &str)]) -> Result<Page, OpenSearchError> {
    let query = query.iter();
    let query: Params = query
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    Page::of(&query, "none are wanted")
}

#[rstest]
#[case::without_parameters(&[], (0, 10))]
#[case::the_second_page(&[("next_token", "5"), ("max_results", "5")], (5, 5))]
fn a_page_begins_and_ends(#[case] query: &[(&str, &str)], #[case] expected: (u32, u32)) {
    let page = page(query).expect("a page");
    assert_eq!((page.from, page.size), expected);
}

#[rstest]
#[case::a_word(&[("max_results", "x")], "For input string: \"x\"")]
#[case::none(&[("max_results", "0")], "Validation Failed: 1: none are wanted;")]
#[case::fewer_than_none(&[("max_results", "-1")], "Validation Failed: 1: none are wanted;")]
#[case::before_the_first(
    &[("next_token", "-1")], "Validation Failed: 1: The starting position must be nonnegative;"
)]
fn a_page_that_cannot_be(#[case] query: &[(&str, &str)], #[case] expected: &str) {
    let refused = page(query).expect_err("no page");
    assert_eq!(refused.reason(), expected);
}

#[rstest]
#[case::a_full_page(2, json!({"found": [0, 1], "next_token": 9}))]
#[case::the_last_page(1, json!({"found": [0]}))]
fn a_full_page_says_where_the_next_begins(#[case] count: u32, #[case] expected: Value) {
    let page = Page { from: 7, size: 2 };
    let found = (0..count).map(Value::from).collect();
    assert_eq!(page.answer("found", found), expected);
}
