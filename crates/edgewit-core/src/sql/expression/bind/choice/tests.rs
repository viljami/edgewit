//! The functions and forms that choose a value, as OpenSearch 3.10.1's SQL plugin computes them.

use crate::sql::expression::tests::{Answer, assert_answers};

const ANSWERS: &[Answer] = &[
    ("if(n>2,'x','y')", "keyword", "string", r#""y" "x" "y" "x""#),
    ("if(n>2,1,2.5)", "double", "", "2.5 1 2.5 1"),
    ("if(n>2,1,2.5)", "", "double", "2.5 1.0 2.5 1.0"),
    ("ifnull(f,0)", "double", "", "1.5 2.5 0 0.5 9.0"),
    ("ifnull(f,0)", "", "double", "1.5 2.5 0.0 0.5 9.0"),
    ("ifnull(null,1)", "integer", "", "1"),
    ("nullif(n,1)", "integer", "int", "null 2 3 -4 5"),
    (
        "case when n>2 then 'big' when n>0 then 'mid' else 'small' end",
        "keyword",
        "",
        r#""mid" "big" "small" "big""#,
    ),
    ("case when n>9 then 1 end", "integer", "", "null"),
    (
        "case n when 1 then 'one' else 'other' end",
        "keyword",
        "",
        r#""one" "other""#,
    ),
    ("ifnull(n,1.5)", "double", "", "1 2 3 -4 5"),
    ("ifnull(n,1.5)", "", "double", "1.0 2.0 3.0 -4.0 5.0"),
    (
        "nullif(k,'a')",
        "keyword",
        "string",
        r#"null "b" null "c" "Ab""#,
    ),
    (
        "case when b then 1 else null end",
        "integer",
        "",
        "1 null 1 null",
    ),
    ("isnull(f)", "", "boolean", "false true false"),
    ("isnotnull(f)", "", "boolean", "true false true"),
    (
        "case(n>2,'big',n>0,'mid' else 'small')",
        "",
        "string",
        r#""mid" "big" "small" "big""#,
    ),
];

#[test]
fn answers_are_opensearchs() {
    assert_answers(ANSWERS);
}
