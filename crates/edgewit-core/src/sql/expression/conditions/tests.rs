//! `LIKE` and `REGEXP`, as OpenSearch 3.10.1's SQL plugin computes them.

use crate::sql::expression::tests::{Answer, assert_answers};

const ANSWERS: &[Answer] = &[
    (
        "k like 'A%'",
        "boolean",
        "boolean",
        "true false true false true",
    ),
    (
        "k not like 'a%'",
        "boolean",
        "",
        "false true false true false",
    ),
    ("k regexp 'a.*'", "integer", "", "1 0 1 0"),
    ("k regexp 'a.*'", "", "boolean", "true false true false"),
    ("k regexp 'A'", "integer", "", "0"),
    ("k regexp 'A'", "", "boolean", "false true"),
    ("k regexp 'Ab|b'", "integer", "", "0 1 0 1"),
    ("k regexp 'Ab|b'", "", "boolean", "false true false true"),
];

#[test]
fn answers_are_opensearchs() {
    assert_answers(ANSWERS);
}
