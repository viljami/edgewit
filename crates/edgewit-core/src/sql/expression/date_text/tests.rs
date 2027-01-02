//! Dates written and read by a pattern, as OpenSearch 3.10.1's SQL plugin computes them.

use crate::sql::expression::tests::{Answer, assert_answers};

const ANSWERS: &[Answer] = &[
    (
        "str_to_date('2024-01-02 03:04:05','%Y-%m-%d %H:%i:%s')",
        "timestamp",
        "timestamp",
        r#""2024-01-02 03:04:05""#,
    ),
    (
        "str_to_date('01,5,2013','%d,%m,%Y')",
        "timestamp",
        "timestamp",
        r#""2013-05-01 00:00:00""#,
    ),
    ("str_to_date('x','%Y')", "timestamp", "timestamp", "null"),
    (
        "date_format(ts,'%a %b %c %D %d %e %f %H %h %I %i %j %k %l %M %m %p %r %S %s %T %U %u %V %v %W %w %X %x %Y %y %% q %q')",
        "keyword",
        "string",
        r#""Wed Jan 01 31st 31 31 000000 10 10 10 15 031 10 10 January 01 AM 10:15:30 AM 30 30 10:15:30 4 5 4 5 Wednesday 3 2024 2024 2024 24 % q q" "Thu Feb 02 29th 29 29 123000 23 11 11 59 060 23 11 February 02 PM 11:59:59 PM 59 59 23:59:59 8 9 8 9 Thursday 4 2024 2024 2024 24 % q q" "Sun Dec 12 31st 31 31 000000 00 12 12 00 365 0 12 December 12 AM 12:00:00 AM 00 00 00:00:00 53 52 53 52 Sunday 7 2023 2023 2023 23 % q q" null "Sun Jul 07 4th 04 4 000000 12 12 12 00 185 12 12 July 07 PM 12:00:00 PM 00 00 12:00:00 27 26 27 26 Sunday 7 1999 1999 1999 99 % q q""#,
    ),
    (
        "date_format(DATE('2024-01-01'),'%H')",
        "keyword",
        "string",
        r#""00""#,
    ),
    (
        "time_format(ts,'%H:%i %Y %d %f')",
        "keyword",
        "string",
        r#""10:15 0000 00 000000" "23:59 0000 00 123000" "00:00 0000 00 000000" null "12:00 0000 00 000000""#,
    ),
    (
        "time_format('10:11:12','%r %T %p %k %l')",
        "keyword",
        "string",
        r#""10:11:12 AM 10:11:12 AM 10 10""#,
    ),
    (
        "get_format(DATE,'USA')",
        "keyword",
        "string",
        r#""%m.%d.%Y""#,
    ),
    (
        "get_format(TIME,'EUR')",
        "keyword",
        "string",
        r#""%H.%i.%s""#,
    ),
    (
        "get_format(TIMESTAMP,'ISO')",
        "keyword",
        "string",
        r#""%Y-%m-%d %H:%i:%s""#,
    ),
    (
        "date_format(ts,'yyyy-MM-dd')",
        "keyword",
        "string",
        r#""2024-01-31" "2024-02-29" "2023-12-31" null "1999-07-04""#,
    ),
    (
        "date_format(DATE('2024-01-31'),'yyyy HH:mm')",
        "keyword",
        "string",
        r#""2024 00:00""#,
    ),
    (
        "date_format(ts,'yyyy %Y')",
        "keyword",
        "string",
        r#""2024 2024" "2023 2023" null "1999 1999""#,
    ),
    (
        "str_to_date('2024-05','%Y-%m')",
        "timestamp",
        "timestamp",
        "null",
    ),
    ("str_to_date('2024','%Y')", "timestamp", "timestamp", "null"),
    (
        "str_to_date('2024-05-06 07','%Y-%m-%d %H')",
        "timestamp",
        "timestamp",
        r#""2024-05-06 07:00:00""#,
    ),
    (
        "str_to_date('24-5-6','%y-%c-%e')",
        "timestamp",
        "timestamp",
        r#""2024-05-06 00:00:00""#,
    ),
    (
        "str_to_date('2024-05-06 extra','%Y-%m-%d')",
        "timestamp",
        "timestamp",
        r#""2024-05-06 00:00:00""#,
    ),
    (
        "str_to_date('2024-060','%Y-%j')",
        "timestamp",
        "timestamp",
        "null",
    ),
    (
        "str_to_date('Mon Jan 1 2024','%a %b %e %Y')",
        "timestamp",
        "timestamp",
        r#""2024-01-01 00:00:00""#,
    ),
    (
        "str_to_date('2024-05-06 1:2:3.5','%Y-%m-%d %H:%i:%s.%f')",
        "timestamp",
        "timestamp",
        r#""2024-05-06 01:02:03""#,
    ),
    ("time_format(ts,'%a %b')", "keyword", "", "null"),
    ("time_format(ts,'%y %m %c %e %D')", "keyword", "", "null"),
    ("time_format(ts,'%j')", "keyword", "", "null"),
    ("time_format(ts,'%U')", "keyword", "", "null"),
    ("time_format(ts,'%M')", "keyword", "", "null"),
    ("time_format(ts,'%W')", "keyword", "", "null"),
    ("time_format(ts,'%w')", "keyword", "", "null"),
    ("time_format(ts,'%X %x')", "keyword", "", "null"),
    (
        "time_format(ts,'%f %s %S %i %h %I %l %p')",
        "keyword",
        "string",
        r#""000000 30 30 15 10 10 10 AM" "123000 59 59 59 11 11 11 PM" "000000 00 00 00 12 12 12 AM" null "000000 00 00 00 12 12 12 PM""#,
    ),
    ("get_format(DATE,'nope')", "keyword", "string", "null"),
];

#[test]
fn answers_are_opensearchs() {
    assert_answers(ANSWERS);
}
