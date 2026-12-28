use crate::sql::expression::tests::answers::calls;

/// Calls and what OpenSearch 3.10.1 answers.
const CALLS: &[(&str, &str)] = &[
    (
        r#"json_extract('{"a":[{"b":1},{"b":2}]}', 'a{}.b')"#,
        r#"string "[1,2]""#,
    ),
    (
        r#"json_extract('{"a":[{"b":1},{"b":2}]}', 'a{0}.b')"#,
        r#"string "1""#,
    ),
    (
        r#"json_extract('{"a":[{"b":1},{"b":2}]}', 'a{1}')"#,
        r#"string "{\"b\":2}""#,
    ),
    (
        r#"json_extract('{"a":[{"b":1},{"b":2}]}', 'a')"#,
        r#"string "[{\"b\":1},{\"b\":2}]""#,
    ),
    (
        r#"json_extract('{"a":[{"b":1},{"b":2}]}', 'a{}')"#,
        r#"string "[{\"b\":1},{\"b\":2}]""#,
    ),
    (r#"json_extract('{"a":{"b":1}}', 'a.b')"#, r#"string "1""#),
    (r#"json_extract('{"a":{"b":1}}', 'a.c')"#, "string null"),
    (
        r#"json_extract('{"a":{"b":"x"}}', 'a.b', 'a')"#,
        r#"string "[\"x\",{\"b\":\"x\"}]""#,
    ),
    (r#"json_extract('{"a":"x"}', 'a')"#, r#"string "x""#),
    (r#"json_extract('{"a":null}', 'a')"#, "string null"),
    (r#"json_extract('{"a":1}', '$.a')"#, r#"string "1""#),
    ("json_extract('{a', 'a')", "string null"),
    (r#"json_extract('{"a":1}')"#, "string null"),
    ("json_extract('[1,2]', '{0}')", r#"string "1""#),
    (r#"json_extract('{"a":1.50}', 'a')"#, r#"string "1.5""#),
    (r#"json_extract('{"a":1e3}', 'a')"#, r#"string "1000.0""#),
    (r#"json_extract('{"a":true}', 'a')"#, r#"string "true""#),
    (
        r#"json_extract('{"a":12345678901234567890}', 'a')"#,
        r#"string "12345678901234567890""#,
    ),
    (
        r#"json_extract('{"a":{"z":1,"b":2.0}}', 'a')"#,
        r#"string "{\"z\":1,\"b\":2.0}""#,
    ),
    (
        r#"json_extract('{"a":{"z":1,"b":2.0}}', '')"#,
        r#"string "{\"a\":{\"z\":1,\"b\":2.0}}""#,
    ),
    (
        r#"json_extract('{"a":{"z":1,"b":2.0}}', '$')"#,
        r#"string "{\"a\":{\"z\":1,\"b\":2.0}}""#,
    ),
    (
        r#"json_extract('{"a":"x"}', '')"#,
        r#"string "{\"a\":\"x\"}""#,
    ),
    (r#"json_extract('{"a b":1}', 'a b')"#, "string null"),
    (r#"json_extract('{"a":[1,2,3]}', 'a{-1}')"#, r#"string "3""#),
    (r#"json_extract('{"a":[1,2,3]}', 'a{9}')"#, "string null"),
    (
        r#"json_extract('{"a":[1,2,3]}', 'a{0,2}')"#,
        r#"string "[1,3]""#,
    ),
    (
        r#"json_extract('{"a":[1,2,3]}', 'a{0:2}')"#,
        r#"string "[1,2]""#,
    ),
    (
        r#"json_extract('{"a":[1,2,3]}', 'a{ 1 }')"#,
        r#"string "2""#,
    ),
    (
        r#"json_extract('{"a":[1,2,3]}', 'a{1')"#,
        "IllegalArgumentException: Unmatched { in input when converting json path",
    ),
    (r#"json_extract('{"a":[1,2,3]}', 'a[1]')"#, r#"string "2""#),
    (
        r#"json_extract('{"a":[[1,2],[3]]}', 'a{}{}')"#,
        r#"string "[1,2,3]""#,
    ),
    (
        r#"json_extract('{"a":[[1,2],[3]]}', 'a{}{0}')"#,
        r#"string "[1,3]""#,
    ),
    (r#"json_extract('{"a":[]}', 'a{}')"#, r#"string "[]""#),
    (r#"json_extract('{"a":[]}', 'a')"#, r#"string "[]""#),
    (r#"json_extract('{"a":{}}', 'a')"#, r#"string "{}""#),
    (
        r#"json_extract('{"a":{"b":{"c":1}}}', 'a..c')"#,
        r#"string "[1]""#,
    ),
    (
        r#"json_extract('{"a":{"b":1,"c":2}}', 'a.*')"#,
        r#"string "[1,2]""#,
    ),
    (
        r#"json_extract('{"a":[{"b":1},{"c":2}]}', 'a{}.b')"#,
        r#"string "[1]""#,
    ),
    (
        r#"json_extract('{"a":1}', 'a', 'b')"#,
        r#"string "[1,null]""#,
    ),
    (
        r#"json_extract('{"a":null,"b":[null]}', 'a', 'b')"#,
        r#"string "[null,[null]]""#,
    ),
    (r#"json_extract('{"a":"x\\"y"}', 'a')"#, r#"string "x\"y""#),
    (
        r#"json_extract('{"a":["x"]}', 'a{}')"#,
        r#"string "[\"x\"]""#,
    ),
    ("json_extract(k, 'a')", "string null"),
    (
        "json_extract(j, 'a')",
        r#"string {"each":["{\"b\":1}",null,null]}"#,
    ),
    (
        r#"json_extract('{"a":1}', k)"#,
        r#"string {"each":[null,"{\"a\":1}",null]}"#,
    ),
    (r#"json_extract('{"a":1,"a":2}', 'a')"#, r#"string "2""#),
    (r#"json_extract('{"a-b":1}', 'a-b')"#, r#"string "1""#),
    (
        r#"json_extract('{"a/b":1,"1":2}', 'a/b', '1')"#,
        r#"string "[1,2]""#,
    ),
    (
        r#"json_extract('{"a":"é😀"}', 'a', 'a')"#,
        r#"string "[\"é😀\",\"é😀\"]""#,
    ),
    (r#"json_extract('{"a":1}', 'b{}')"#, "string null"),
    (r#"json_extract('{"a":1}', 'a{}')"#, r#"string "[]""#),
    (r#"json_extract('{"a":1}', 'b{}.c')"#, "string null"),
    (
        r#"json_extract('{"a":[1,2,3]}', 'a{5,6}')"#,
        r#"string "[]""#,
    ),
    (
        r#"json_extract('{"a":[1,2,3]}', 'a{1:}')"#,
        r#"string "[2,3]""#,
    ),
    (
        r#"json_extract('{"a":[1,2,3]}', 'a{:-1}')"#,
        r#"string "[1,2]""#,
    ),
    (r#"json_extract('{"a":[1,2,3]}', 'a{x}')"#, "string null"),
    (r#"json_extract('{"a":[1,2,3]}', "a['b']")"#, "string null"),
    (
        r#"json_extract('{"a":{"b":1}}', "a['b']")"#,
        r#"string "1""#,
    ),
    (r#"json_extract('{"a":[{"b":1}]}', 'a.b')"#, "string null"),
    (r#"json_extract('{"a":1}', 'a.')"#, "string null"),
    (r#"json_extract('{"a":1}', '.a')"#, r#"string "[1]""#),
    (r#"json_extract('{"a":1}', '..a')"#, "string null"),
    (
        r#"json_extract('{"a":{"b":null}}', 'a{}.b')"#,
        r#"string "[]""#,
    ),
    (
        r#"json_extract('{"a":{"b":null}}', 'a.*')"#,
        r#"string "[null]""#,
    ),
    (
        r#"json_extract('{"a":[1,[2,3]]}', 'a{1}{0}')"#,
        r#"string "2""#,
    ),
    (
        r#"json_extract('{"a":1.0,"b":100000000.0,"c":1e-5}', 'a', 'b', 'c')"#,
        r#"string "[1.0,1.0E8,1.0E-5]""#,
    ),
    (
        r#"json_extract('{"a":100000000.0}', 'a')"#,
        r#"string "1.0E8""#,
    ),
    (r#"json_extract('{"$a":1}', '$a')"#, "string null"),
    (r#"json_extract('{"a":[{"b":1}]}', 'a{0}b')"#, "string null"),
    (r#"json_extract('{"a":{"b":1}}', 'a..')"#, "string null"),
    (r#"json_extract('{"a":{"b":1}}', 'a...b')"#, "string null"),
    (
        r#"json_extract('{"a":{"x":{"b":1}}}', 'a..b')"#,
        r#"string "[1]""#,
    ),
];

#[test]
fn calls_answer_as_in_opensearch() {
    calls(CALLS);
}
