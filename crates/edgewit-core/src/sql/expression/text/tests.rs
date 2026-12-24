//! The string functions, as OpenSearch 3.10.1's SQL plugin computes them.

use crate::sql::expression::tests::{Answer, assert_answers};

const ANSWERS: &[Answer] = &[
    ("upper('aé')", "keyword", "string", r#""AÉ""#),
    ("lower('AÉ')", "keyword", "string", r#""aé""#),
    ("trim('  a ')", "keyword", "string", r#""a""#),
    ("ltrim('  a ')", "keyword", "string", r#""a ""#),
    ("rtrim(' a  ')", "keyword", "string", r#"" a""#),
    ("length('aé')", "integer", "", "3"),
    ("length('aé')", "", "int", "2"),
    ("concat('a','b','c')", "keyword", "string", r#""abc""#),
    ("concat_ws(',','a','b')", "keyword", "string", r#""a,b""#),
    ("substring('hello',2)", "keyword", "string", r#""ello""#),
    ("substring('hello',2,3)", "keyword", "string", r#""ell""#),
    ("substring('hello',-3,2)", "keyword", "", r#""ll""#),
    ("substring('hello',-3,2)", "", "string", r#""""#),
    ("substr('hello',0)", "keyword", "", r#""""#),
    ("substr('hello',0)", "", "string", r#""hello""#),
    ("left('hello',2)", "keyword", "string", r#""he""#),
    ("left('hello',9)", "keyword", "string", r#""hello""#),
    ("right('hello',3)", "keyword", "string", r#""llo""#),
    ("right('hello',9)", "keyword", "string", r#""hello""#),
    ("right('abc',0)", "keyword", "string", r#""""#),
    ("locate('z','abc')", "integer", "int", "0"),
    ("locate('b','abcb')", "integer", "int", "2"),
    ("locate('b','abcb',3)", "integer", "int", "4"),
    ("locate('','abc')", "integer", "int", "1"),
    ("position('b' IN 'abc')", "integer", "int", "2"),
    ("replace('aaa','a','b')", "keyword", "string", r#""bbb""#),
    ("replace('abc','','-')", "keyword", "string", r#""-a-b-c-""#),
    ("reverse('abc')", "keyword", "string", r#""cba""#),
    ("ascii('a')", "integer", "int", "97"),
    ("ascii('')", "integer", "int", "0"),
    ("ascii('é')", "integer", "int", "233"),
    ("strcmp('a','b')", "integer", "int", "-1"),
    ("strcmp('b','a')", "integer", "int", "1"),
    ("strcmp('a','a')", "integer", "int", "0"),
    ("upper(null)", "keyword", "", "null"),
    ("substring('hello',0,3)", "keyword", "", r#""""#),
    ("substring('hello',0,3)", "", "string", r#""he""#),
    ("substring('hello',-3)", "keyword", "", r#""llo""#),
    ("substring('hello',-3)", "", "string", r#""hello""#),
    ("strcmp('a','c')", "integer", "int", "-1"),
    ("concat('a',null)", "keyword", "", "null"),
    ("concat_ws(',','a',null)", "keyword", "", "null"),
    (
        "upper(t)",
        "keyword",
        "string",
        r#""HELLO A" "HELLO B" "HELLO A" "HELLO C" "HELLO AB""#,
    ),
    ("length(t)", "integer", "int", "7 8"),
];

#[test]
fn answers_are_opensearchs() {
    assert_answers(ANSWERS);
}
