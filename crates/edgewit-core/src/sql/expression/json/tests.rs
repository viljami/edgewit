use crate::sql::expression::tests::answers::calls;

/// Calls and what OpenSearch 3.10.1 answers.
const CALLS: &[(&str, &str)] = &[
    (r#"json('{"a":1}')"#, r#"string "{\"a\":1}""#),
    ("json('{a')", "string null"),
    ("json('[1, 2]')", r#"string "[1, 2]""#),
    ("json('1')", r#"string "1""#),
    (
        "json(null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (r#"json_valid('{"a":1}')"#, "boolean true"),
    ("json_valid('{a')", "boolean false"),
    (
        "json_valid(null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (
        "json_object('a', 1, 'b', 'x')",
        r#"string "{\"a\":1,\"b\":\"x\"}""#,
    ),
    ("json_object('a', array(1, 2))", r#"string "{\"a\":[1,2]}""#),
    (
        "json_object('a', json_object('b', 1))",
        r#"string "{\"a\":\"{\\\"b\\\":1}\"}""#,
    ),
    (
        "json_object('a', null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (
        "json_object('a', 1.5, 'c', true)",
        r#"string "{\"a\":1.5,\"c\":true}""#,
    ),
    (
        "json_object('b', 1, 'a', 2)",
        r#"string "{\"a\":2,\"b\":1}""#,
    ),
    ("json_object('a', 1, 'a', 2)", r#"string "{\"a\":2}""#),
    (
        "json_array(1, 'a', true, null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    ("json_array()", r#"string "[]""#),
    ("json_array(json_array(1))", r#"string "[\"[1]\"]""#),
    ("json_array_length('[1,2,3]')", "int 3"),
    (r#"json_array_length('{"a":1}')"#, "int null"),
    ("json_array_length('x')", "int null"),
    (
        "json_array_length(null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (
        r#"json_keys('{"a":1,"b":{"c":2}}')"#,
        r#"string "[\"a\",\"b\"]""#,
    ),
    ("json_keys('[1]')", "string null"),
    (
        "json_object('name', 1, 'age', 2, 'zeta', 3, 'alpha', 4, 'id', 5)",
        r#"string "{\"zeta\":3,\"alpha\":4,\"name\":1,\"id\":5,\"age\":2}""#,
    ),
    (
        "json_object('aaaa', 1, 'bbbb', 2, 'cc', 3, 'dd', 4, 'e1', 5, 'k9', 6, 'user', 7, 'time', 8, 'x', 9, 'yy', 10, 'message', 11, 'status', 12, 'path', 13)",
        r#"string "{\"cc\":3,\"dd\":4,\"yy\":10,\"e1\":5,\"message\":11,\"aaaa\":1,\"bbbb\":2,\"k9\":6,\"path\":13,\"x\":9,\"time\":8,\"user\":7,\"status\":12}""#,
    ),
    (
        "json_object('a', n)",
        r#"string {"each":["{\"a\":5}","{\"a\":null}","{\"a\":-7}"]}"#,
    ),
    (
        "json_object('a', k)",
        r#"string {"each":["{\"a\":\"blue\"}","{\"a\":\"\"}","{\"a\":null}"]}"#,
    ),
    (
        "json_object('a', ts)",
        r#"string {"each":["{\"a\":\"2024-01-02 03:04:05\"}","{\"a\":\"2024-07-02 13:04:05.123\"}","{\"a\":null}"]}"#,
    ),
    (
        "json_object('a', 10000000000)",
        r#"string "{\"a\":10000000000}""#,
    ),
    (
        r#"json_object('a', 'é"\\/')"#,
        r#"string "{\"a\":\"é\\\"\\\\/\"}""#,
    ),
    (
        "json_object('a', j)",
        r#"string {"each":["{\"a\":\"{\\\"a\\\":{\\\"b\\\":1}}\"}","{\"a\":\"[1,2]\"}","{\"a\":null}"]}"#,
    ),
    ("json_object()", r#"string "{}""#),
    (
        "json_array(n, k)",
        r#"string {"each":["[5,\"blue\"]","[null,\"\"]","[-7,null]"]}"#,
    ),
    ("json_array(1, 'a', true)", r#"string "[1,\"a\",true]""#),
    (
        "json_array(2.5, 10000000000)",
        r#"string "[2.5,10000000000]""#,
    ),
    ("json_array(array(1, 'x'))", r#"string "[[\"1\",\"x\"]]""#),
    ("json(k)", "string null"),
    (
        r#"json('{"b":1, "a": [1 , 2]}')"#,
        r#"string "{\"b\":1, \"a\": [1 , 2]}""#,
    ),
    ("json('')", "string null"),
    ("json(' 1 ')", r#"string " 1 ""#),
    ("json('01')", "string null"),
    ("json('1 2')", r#"string "1 2""#),
    (r#"json('{"a":1} x')"#, r#"string "{\"a\":1} x""#),
    (r"json('\'a\'')", "string null"),
    ("json('NaN')", "string null"),
    ("json_valid('')", "boolean false"),
    ("json_valid('1')", "boolean true"),
    ("json_valid('nul')", "boolean false"),
    ("json_valid('null')", "boolean true"),
    (r#"json_valid('{"a":1,}')"#, "boolean false"),
    (r#"json_valid('{"a":1} x')"#, "boolean true"),
    (
        "json_valid(1)",
        "ExpressionEvaluationException: JSON_VALID function expects {[STRING]}, but got [INTEGER]",
    ),
    ("json_valid(k)", r#"boolean {"each":[false,false,null]}"#),
    (r#"json_valid("{'a':1}")"#, "boolean false"),
    ("json('null')", r#"string "null""#),
    ("json_array_length('[]')", "int 0"),
    ("json_array_length('[1')", "int null"),
    (
        "json_array_length(5)",
        "ExpressionEvaluationException: JSON_ARRAY_LENGTH function expects {[STRING]}, but got [INTEGER]",
    ),
    (
        "json_array_length(array(1))",
        "ExpressionEvaluationException: JSON_ARRAY_LENGTH function expects {[STRING]}, but got [ARRAY]",
    ),
    ("json_keys('{}')", r#"string "[]""#),
    ("json_keys('1')", "string null"),
    (r#"json_keys('{"b":1,"a":2}')"#, r#"string "[\"b\",\"a\"]""#),
    ("json_keys(j)", r#"string {"each":["[\"a\"]",null,null]}"#),
    (r#"json_keys('{"é":1}')"#, r#"string "[\"é\"]""#),
    (r#"json_keys('{"a":1,"a":2}')"#, r#"string "[\"a\"]""#),
    (r#"json_array_length('[{"a":1}, 2]')"#, "int 2"),
    ("json_array_length(' [1] ')", "int 1"),
    ("json_array_length('[1] x')", "int null"),
    ("json_object('a', array())", r#"string "{\"a\":[]}""#),
    (
        "json_object('a', array(k))",
        r#"string {"each":["{\"a\":[\"blue\"]}","{\"a\":[\"\"]}","{\"a\":[null]}"]}"#,
    ),
    (
        "json_object('a', true, 'b', array(1.0, 2))",
        r#"string "{\"a\":true,\"b\":[1.0,2.0]}""#,
    ),
    (r"json_array('x\ty')", r#"string "[\"x\\\\ty\"]""#),
];

#[test]
fn calls_answer_as_in_opensearch() {
    calls(CALLS);
}
