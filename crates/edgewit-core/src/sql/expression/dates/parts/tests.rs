//! `EXTRACT`, as OpenSearch 3.10.1's SQL plugin computes them.

use crate::sql::expression::tests::{Answer, assert_answers};

const ANSWERS: &[Answer] = &[
    (
        "extract(YEAR FROM ts)",
        "long",
        "bigint",
        "2024 2023 null 1999",
    ),
    ("extract(QUARTER FROM ts)", "long", "bigint", "1 4 null 3"),
    ("extract(WEEK FROM ts)", "long", "bigint", "5 9 52 null 26"),
    (
        "extract(MICROSECOND FROM ts)",
        "long",
        "bigint",
        "0 123000 0 null 0",
    ),
    (
        "extract(SECOND_MICROSECOND FROM ts)",
        "long",
        "bigint",
        "30000000 59123000 0 null 0",
    ),
    (
        "extract(MINUTE_MICROSECOND FROM ts)",
        "long",
        "bigint",
        "1530000000 5959123000 0 null 0",
    ),
    (
        "extract(MINUTE_SECOND FROM ts)",
        "long",
        "bigint",
        "1530 5959 0 null 0",
    ),
    (
        "extract(HOUR_MICROSECOND FROM ts)",
        "long",
        "bigint",
        "101530000000 235959123000 0 null 120000000000",
    ),
    (
        "extract(HOUR_SECOND FROM ts)",
        "long",
        "bigint",
        "101530 235959 0 null 120000",
    ),
    (
        "extract(HOUR_MINUTE FROM ts)",
        "long",
        "bigint",
        "1015 2359 0 null 1200",
    ),
    (
        "extract(DAY_MICROSECOND FROM ts)",
        "long",
        "bigint",
        "31101530000000 29235959123000 31000000000000 null 4120000000000",
    ),
    (
        "extract(DAY_SECOND FROM ts)",
        "long",
        "bigint",
        "31101530 29235959 31000000 null 4120000",
    ),
    (
        "extract(DAY_MINUTE FROM ts)",
        "long",
        "bigint",
        "311015 292359 310000 null 41200",
    ),
    (
        "extract(DAY_HOUR FROM ts)",
        "long",
        "bigint",
        "3110 2923 3100 null 412",
    ),
    (
        "extract(YEAR_MONTH FROM ts)",
        "long",
        "bigint",
        "202401 202402 202312 null 199907",
    ),
    (
        "extract(HOUR FROM TIME('10:11:12'))",
        "long",
        "bigint",
        "10",
    ),
    ("extract(DAY FROM '2024-01-05')", "long", "bigint", "5"),
    (
        "extract(DAY FROM DATE('2024-01-05'))",
        "long",
        "bigint",
        "5",
    ),
    (
        "extract(HOUR FROM DATE('2024-01-05'))",
        "long",
        "bigint",
        "0",
    ),
];

#[test]
fn answers_are_opensearchs() {
    assert_answers(ANSWERS);
}
