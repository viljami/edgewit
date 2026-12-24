//! Dates moved, and the differences between them, as OpenSearch 3.10.1's SQL plugin computes them.

use crate::sql::expression::tests::{Answer, assert_answers};

const ANSWERS: &[Answer] = &[
    (
        "datediff(ts,'2024-01-01')",
        "long",
        "bigint",
        "30 59 -1 null -8947",
    ),
    (
        "timediff('10:00:00','11:00:00')",
        "time",
        "time",
        r#""23:00:00""#,
    ),
    (
        "timediff('11:00:00','10:00:00')",
        "time",
        "time",
        r#""01:00:00""#,
    ),
    (
        "date_add(ts,INTERVAL 1 DAY)",
        "timestamp",
        "timestamp",
        r#""2024-02-01 10:15:30" "2024-03-01 23:59:59.123" "2024-01-01 00:00:00" null "1999-07-05 12:00:00""#,
    ),
    (
        "date_add('2024-01-31',INTERVAL 1 MONTH)",
        "timestamp",
        "timestamp",
        r#""2024-02-29 00:00:00""#,
    ),
    (
        "date_add(DATE('2024-01-31'),INTERVAL 1 HOUR)",
        "timestamp",
        "timestamp",
        r#""2024-01-31 01:00:00""#,
    ),
    (
        "date_sub(ts,INTERVAL 2 WEEK)",
        "timestamp",
        "timestamp",
        r#""2024-01-17 10:15:30" "2024-02-15 23:59:59.123" "2023-12-17 00:00:00" null "1999-06-20 12:00:00""#,
    ),
    (
        "adddate(ts,3)",
        "timestamp",
        "timestamp",
        r#""2024-02-03 10:15:30" "2024-03-03 23:59:59.123" "2024-01-03 00:00:00" null "1999-07-07 12:00:00""#,
    ),
    ("adddate('2024-01-31',1)", "date", "", r#""2024-02-01""#),
    (
        "adddate(ts,INTERVAL 1 HOUR)",
        "timestamp",
        "timestamp",
        r#""2024-01-31 11:15:30" "2024-03-01 00:59:59.123" "2023-12-31 01:00:00" null "1999-07-04 13:00:00""#,
    ),
    (
        "subdate(ts,3)",
        "timestamp",
        "timestamp",
        r#""2024-01-28 10:15:30" "2024-02-26 23:59:59.123" "2023-12-28 00:00:00" null "1999-07-01 12:00:00""#,
    ),
    (
        "addtime(ts,'01:00:00')",
        "timestamp",
        "",
        r#""2024-01-31 11:15:30" "2024-03-01 00:59:59.123" "2023-12-31 01:00:00" null "1999-07-04 13:00:00""#,
    ),
    (
        "addtime('10:00:00','15:00:00')",
        "time",
        "",
        r#""01:00:00""#,
    ),
    (
        "subtime(ts,'01:00:00')",
        "timestamp",
        "",
        r#""2024-01-31 09:15:30" "2024-02-29 22:59:59.123" "2023-12-30 23:00:00" null "1999-07-04 11:00:00""#,
    ),
    (
        "subtime('10:00:00','11:00:00')",
        "time",
        "",
        r#""23:00:00""#,
    ),
    (
        "timestampadd(MONTH,1,ts)",
        "timestamp",
        "timestamp",
        r#""2024-02-29 10:15:30" "2024-03-29 23:59:59.123" "2024-01-31 00:00:00" null "1999-08-04 12:00:00""#,
    ),
    (
        "timestampadd(WEEK,1,ts)",
        "timestamp",
        "timestamp",
        r#""2024-02-07 10:15:30" "2024-03-07 23:59:59.123" "2024-01-07 00:00:00" null "1999-07-11 12:00:00""#,
    ),
    (
        "timestampadd(MICROSECOND,1,ts)",
        "timestamp",
        "timestamp",
        r#""2024-01-31 10:15:30.000001" "2024-02-29 23:59:59.123001" "2023-12-31 00:00:00.000001" null "1999-07-04 12:00:00.000001""#,
    ),
    ("period_add(202401,2)", "integer", "int", "202403"),
    ("period_add(2401,2)", "integer", "int", "202403"),
    ("period_add(202401,-2)", "integer", "int", "202311"),
    ("period_diff(202401,199912)", "integer", "int", "289"),
    ("period_add(7001,1)", "integer", "int", "197002"),
    ("period_add(0,1)", "integer", "int", "null"),
    ("period_add(202413,1)", "integer", "int", "null"),
    ("period_diff(2401,7001)", "integer", "int", "648"),
    (
        "date_add(ts,INTERVAL n DAY)",
        "timestamp",
        "",
        r#""2024-02-01 10:15:30" "2024-03-02 23:59:59.123" "2024-01-03 00:00:00" null "1999-07-09 12:00:00""#,
    ),
    (
        "date_add(ts,INTERVAL (n+1) DAY)",
        "timestamp",
        "",
        r#""2024-02-02 10:15:30" "2024-03-03 23:59:59.123" "2024-01-04 00:00:00" null "1999-07-10 12:00:00""#,
    ),
    (
        "timestampadd(DAY,1,'2024-01-31')",
        "timestamp",
        "timestamp",
        r#""2024-02-01 00:00:00""#,
    ),
    (
        "timestampadd(DAY,n,ts)",
        "timestamp",
        "",
        r#""2024-02-01 10:15:30" "2024-03-02 23:59:59.123" "2024-01-03 00:00:00" null "1999-07-09 12:00:00""#,
    ),
    (
        "timestampdiff(DAY,ts,'2025-01-01 00:00:00')",
        "",
        "bigint",
        "335 306 367 null 9312",
    ),
    (
        "timestampdiff(MONTH,ts,'2025-01-01 00:00:00')",
        "",
        "bigint",
        "11 10 12 null 305",
    ),
    (
        "timestampdiff(SECOND,'2025-01-01 00:00:00',ts)",
        "",
        "bigint",
        "-28993470 -26438400 -31708800 null -804600000",
    ),
    (
        "timestampdiff(DAY,'2024-01-01','2024-01-31')",
        "",
        "bigint",
        "30",
    ),
    (
        "timestampdiff(DAY,DATE('2024-01-01'),ts)",
        "",
        "bigint",
        "30 59 -1 null -8946",
    ),
    (
        "timestampdiff(HOUR,TIME('10:00:00'),TIME('12:00:00'))",
        "",
        "bigint",
        "2",
    ),
];

#[test]
fn answers_are_opensearchs() {
    assert_answers(ANSWERS);
}
