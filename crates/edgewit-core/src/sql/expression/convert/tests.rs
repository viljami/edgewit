//! `CAST`, as OpenSearch 3.10.1's SQL plugin computes them.

use crate::sql::expression::tests::{Answer, assert_answers};

const ANSWERS: &[Answer] = &[
    (
        "cast(n as string)",
        "keyword",
        "string",
        r#""1" "2" "3" "-4" "5""#,
    ),
    ("cast(f as int)", "integer", "int", "1 2 null 0 9"),
    ("cast(-1.7 as int)", "integer", "int", "-1"),
    (
        "cast(n as double)",
        "double",
        "double",
        "1.0 2.0 3.0 -4.0 5.0",
    ),
    ("cast(n as float)", "float", "float", "1.0 2.0 3.0 -4.0 5.0"),
    ("cast(n as long)", "long", "bigint", "1 2 3 -4 5"),
    ("cast('12' as int)", "integer", "int", "12"),
    ("cast('1.5' as double)", "double", "double", "1.5"),
    (
        "cast(ts as date)",
        "date",
        "date",
        r#""2024-01-31" "2024-02-29" "2023-12-31" null "1999-07-04""#,
    ),
    (
        "cast(ts as time)",
        "time",
        "time",
        r#""10:15:30" "23:59:59.123" "00:00:00" null "12:00:00""#,
    ),
    (
        "cast(ts as string)",
        "keyword",
        "string",
        r#""2024-01-31 10:15:30" "2024-02-29 23:59:59.123" "2023-12-31 00:00:00" null "1999-07-04 12:00:00""#,
    ),
    ("cast(b as int)", "integer", "int", "1 0 1 null 0"),
    (
        "cast(b as string)",
        "keyword",
        "",
        r#""true" "false" "true" null "false""#,
    ),
    (
        "cast(b as string)",
        "",
        "string",
        r#""TRUE" "FALSE" "TRUE" null "FALSE""#,
    ),
    ("cast(1.0 as string)", "keyword", "string", r#""1.0""#),
    ("cast(1e3 as string)", "keyword", "", r#""1000.0""#),
    ("cast(0.1 as float)", "float", "float", "0.1"),
    (
        "cast('2024-01-01' as timestamp)",
        "timestamp",
        "timestamp",
        r#""2024-01-01 00:00:00""#,
    ),
    ("cast('true' as boolean)", "boolean", "boolean", "true"),
    ("cast('yes' as boolean)", "boolean", "", "false"),
    ("cast('yes' as boolean)", "", "boolean", "null"),
    ("cast(2 as boolean)", "boolean", "boolean", "true"),
    ("cast(k as boolean)", "boolean", "", "false"),
    ("cast(k as boolean)", "", "boolean", "null"),
    ("cast(3000000000 as int)", "integer", "", "-1294967296"),
    ("cast(3000000000 as int)", "", "int", "null"),
    ("cast(b as double)", "double", "", "1.0 0.0 1.0 null 0.0"),
    (
        "cast(date(ts) as timestamp)",
        "timestamp",
        "timestamp",
        r#""2024-01-31 00:00:00" "2024-02-29 00:00:00" "2023-12-31 00:00:00" null "1999-07-04 00:00:00""#,
    ),
    ("cast(n as boolean)", "boolean", "boolean", "true"),
    (
        "cast(t as string)",
        "keyword",
        "string",
        r#""hello a" "hello b" "hello a" "hello c" "hello Ab""#,
    ),
    ("cast(n as integer)", "integer", "int", "1 2 3 -4 5"),
    ("cast('1.2.3.4' as ip)", "", "ip", r#""1.2.3.4""#),
    ("cast('5.5' as int)", "", "int", "null"),
    ("cast('x' as int)", "", "int", "null"),
    ("cast('x' as double)", "", "double", "null"),
];

#[test]
fn answers_are_opensearchs() {
    assert_answers(ANSWERS);
}
