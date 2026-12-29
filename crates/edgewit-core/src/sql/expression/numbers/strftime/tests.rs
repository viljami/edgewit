use crate::sql::expression::tests::answers::calls;

/// Calls and what OpenSearch 3.10.1 answers.
const CALLS: &[(&str, &str)] = &[
    (
        "strftime(1700000000, '%Y-%m-%d %H:%M:%S')",
        r#"string "2023-11-14 22:13:20""#,
    ),
    (
        "strftime(ts, '%Y %b %d %A %p %I')",
        r#"string {"each":["2024 Jan 02 Tue AM 03","2024 Jul 02 Tue PM 01",null]}"#,
    ),
    ("strftime('x', '%Y')", "string null"),
    ("strftime(1700000000, '%q')", r#"string "%q""#),
    (
        "strftime(1700000000.123, '%F %T.%3N')",
        r#"string "2023-11-14 22:13:20.122""#,
    ),
    ("strftime(0, '%c')", r#"string "Thu Jan 01 00:00:00 1970""#),
    (
        "strftime(1700000000, '%+')",
        r#"string "Tue Nov 14 22:13:20 UTC 2023""#,
    ),
    (
        "strftime(1700000000, '%Ez %z %:z %::z %:::z %Z')",
        r#"string "+0 +0000 +00:00 +00:00:20 +00 UTC""#,
    ),
    (
        "strftime(1700000000, '%f %k %e %s %X %x')",
        r#"string "000000 22 14 1700000000 22:13:20 11/14/2023""#,
    ),
    (
        "strftime(1700000000, '%a %w %j %V %U %B %C %g %G %y')",
        r#"string "Tue 2 318 46 45 Nov 20 23 2023 23""#,
    ),
    (
        "strftime(1700000000.123456, '%N %3N %6N %9N %Q %3Q %6Q %9Q')",
        r#"string "123456001 123 123456 123456001 123 123 123456 123456001""#,
    ),
    ("strftime(1700000000, '%%Y %%%Y')", r#"string "%Y %2023""#),
    ("strftime(1700000000, 'plain')", r#"string "plain""#),
    ("strftime(1700000000, '')", r#"string """#),
    (
        "strftime(1700000000, '%_d %D %h %n')",
        r#"string "%_d %D %h %n""#,
    ),
    ("strftime(-1, '%F %T')", r#"string "1969-12-31 23:59:59""#),
    ("strftime(-1.5, '%F %T')", r#"string "1969-12-31 23:59:58""#),
    ("strftime(1700000000000, '%F')", r#"string "2023-11-14""#),
    ("strftime(99999999999, '%F')", "string null"),
    ("strftime(32536771199, '%F')", r#"string "3001-01-18""#),
    ("strftime(32536771200, '%F')", "string null"),
    (
        "strftime(true, '%F')",
        "ExpressionEvaluationException: STRFTIME function expects {[INTEGER,STRING]|[DOUBLE,STRING]|[TIMESTAMP,STRING]}, but got [BOOLEAN,STRING]",
    ),
    (
        "strftime(date('2024-02-03'), '%F %T')",
        r#"string "2024-02-03 00:00:00""#,
    ),
    (
        "strftime(time('10:11:12'), '%T')",
        r#"string "10:11:12""#,
    ),
    // A time without a date is today's.
    (
        "if(strftime(time('10:11:12'), '%F') = strftime(now(), '%F'), 'today', 'another day')",
        r#"string "today""#,
    ),
    (
        "strftime(n, '%F')",
        r#"string {"each":["1970-01-01",null,"1969-12-31"]}"#,
    ),
    ("strftime(ts, k)", r#"string {"each":["blue","",null]}"#),
    (
        "strftime(ts, 5)",
        "ExpressionEvaluationException: STRFTIME function expects {[INTEGER,STRING]|[DOUBLE,STRING]|[TIMESTAMP,STRING]}, but got [TIMESTAMP,INTEGER]",
    ),
    ("strftime('2024-01-02 03:04:05', '%F')", "string null"),
    (
        "strftime(1700000000)",
        "ExpressionEvaluationException: STRFTIME function expects {[INTEGER,STRING]|[DOUBLE,STRING]|[TIMESTAMP,STRING]}, but got [INTEGER]",
    ),
    ("strftime(1704067200, '%U %V %G')", r#"string "00 01 2024""#),
    ("strftime(1736000000, '%U %V %G')", r#"string "00 01 2025""#),
    ("strftime(date('2022-01-02'), '%U')", r#"string "01""#),
    (
        "strftime(timestamp('2022-01-01 00:00:00'), '%U')",
        r#"string "00""#,
    ),
    (
        "strftime(timestamp('2024-01-07 00:00:00'), '%U')",
        r#"string "01""#,
    ),
];

#[test]
fn calls_answer_as_in_opensearch() {
    calls(CALLS);
}
