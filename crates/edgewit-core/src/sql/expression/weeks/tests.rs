//! Weeks and the names of days and months, as OpenSearch 3.10.1's SQL plugin computes them.

use crate::sql::expression::tests::{Answer, assert_answers};

const ANSWERS: &[Answer] = &[
    ("dayofweek(ts)", "integer", "int", "4 5 1 null 1"),
    ("day_of_week(ts)", "integer", "int", "4 5 1 null 1"),
    ("weekday(ts)", "integer", "int", "2 3 6 null 6"),
    ("week(ts)", "integer", "int", "4 8 53 null 27"),
    ("week(ts,1)", "integer", "int", "5 9 52 null 26"),
    ("week('2024-01-01',3)", "integer", "int", "1"),
    ("week('2023-12-31',6)", "integer", "int", "1"),
    ("week_of_year(ts)", "integer", "int", "4 8 53 null 27"),
    ("weekofyear(ts)", "integer", "", "4 8 53 null 27"),
    (
        "yearweek(ts)",
        "integer",
        "int",
        "202404 202408 202353 null 199927",
    ),
    (
        "yearweek(ts,1)",
        "integer",
        "int",
        "202405 202409 202352 null 199926",
    ),
    (
        "dayname(ts)",
        "keyword",
        "string",
        r#""Wednesday" "Thursday" "Sunday" null "Sunday""#,
    ),
    (
        "monthname(ts)",
        "keyword",
        "string",
        r#""January" "February" "December" null "July""#,
    ),
    (
        "dayname('2024-01-01 10:00:00')",
        "keyword",
        "string",
        r#""Monday""#,
    ),
    ("yearweek('2023-01-01')", "integer", "int", "202301"),
    ("yearweek('2023-01-01',0)", "integer", "int", "202301"),
];

#[test]
fn answers_are_opensearchs() {
    assert_answers(ANSWERS);
}
