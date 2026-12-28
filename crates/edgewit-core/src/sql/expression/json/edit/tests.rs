use crate::sql::expression::tests::answers::calls;

/// Calls and what OpenSearch 3.10.1 answers.
const CALLS: &[(&str, &str)] = &[
    (
        r#"json_delete('{"a":1,"b":2}', 'a')"#,
        r#"string "{\"b\":2}""#,
    ),
    (
        r#"json_delete('{"a":[{"b":1,"c":3},{"b":2}]}', 'a{}.b')"#,
        r#"string "{\"a\":[{\"c\":3},{}]}""#,
    ),
    (r#"json_delete('{"a":1}', 'z')"#, r#"string "{\"a\":1}""#),
    (
        r#"json_delete('{"a":[1,2]}', 'a{0}')"#,
        r#"string "{\"a\":[2]}""#,
    ),
    (
        r#"json_set('{"a":[{"b":1},{"b":2}]}', 'a{}.b', 9)"#,
        r#"string "{\"a\":[{\"b\":9},{\"b\":9}]}""#,
    ),
    (
        r#"json_set('{"a":[{"b":1},{"b":2}]}', 'a{0}.b', 'x')"#,
        r#"string "{\"a\":[{\"b\":\"x\"},{\"b\":2}]}""#,
    ),
    (
        r#"json_set('{"a":1}', 'z', 9)"#,
        r#"string "{\"a\":1,\"z\":\"9\"}""#,
    ),
    (
        r#"json_set('{"a":1}', 'a', json_object('x', 1))"#,
        r#"string "{\"a\":\"{\\\"x\\\":1}\"}""#,
    ),
    (
        r#"json_append('{"a":[1]}', 'a', 2)"#,
        r#"string "{\"a\":[1,2]}""#,
    ),
    (
        r#"json_append('{"a":[1]}', 'a', json_array(2, 3))"#,
        r#"string "{\"a\":[1,\"[2,3]\"]}""#,
    ),
    (
        r#"json_append('{"a":[{"b":[1]},{"b":[2]}]}', 'a{}.b', 'x')"#,
        r#"string "{\"a\":[{\"b\":[1,\"x\"]},{\"b\":[2,\"x\"]}]}""#,
    ),
    (r#"json_append('{"a":1}', 'a', 2)"#, r#"string "{\"a\":1}""#),
    (r#"json_append('{"a":1}', 'z', 2)"#, r#"string "{\"a\":1}""#),
    (
        r#"json_extend('{"a":[1]}', 'a', json_array(2, 3))"#,
        r#"string "{\"a\":[1,2.0,3.0]}""#,
    ),
    (
        r#"json_extend('{"a":[1]}', 'a', 2)"#,
        r#"string "{\"a\":[1,2]}""#,
    ),
    (
        r#"json_extend('{"a":[1]}', 'a', '[2,3]')"#,
        r#"string "{\"a\":[1,2.0,3.0]}""#,
    ),
    (
        r#"json_delete('{"a":1,"b":2,"c":{"d":3}}', 'a', 'c.d')"#,
        r#"string "{\"b\":2,\"c\":{}}""#,
    ),
    (
        r#"json_delete('{"b":1.50, "a" : [1e3, null, "x"]}', 'z')"#,
        r#"string "{\"b\":1.5,\"a\":[1000.0,null,\"x\"]}""#,
    ),
    (r#"json_delete('{"a":1}')"#, r#"string "{\"a\":1}""#),
    ("json_delete('[1,2]', '{0}')", r#"string "[2]""#),
    ("json_delete('5', 'a')", r#"string "5""#),
    (
        r#"json_delete('{"a":[1,2,3]}', 'a{}')"#,
        r#"string "{\"a\":[]}""#,
    ),
    (
        r#"json_delete('{"a":[1,2,3]}', 'a{7}')"#,
        r#"string "{\"a\":[1,2,3]}""#,
    ),
    (r#"json_delete('{"a":1,"b":2}', '*')"#, r#"string "{}""#),
    (
        r#"json_set('{"a":1}', 'a', 'x', 'b', 2)"#,
        r#"string "{\"a\":\"x\",\"b\":\"2\"}""#,
    ),
    (
        r#"json_set('{"a":1}', 'a', 2.5)"#,
        r#"string "{\"a\":2.5}""#,
    ),
    (
        r#"json_set('{"a":1}', 'a', true)"#,
        r#"string "{\"a\":true}""#,
    ),
    (
        r#"json_set('{"a":1}', 'a', n)"#,
        r#"string {"each":["{\"a\":5}",null,"{\"a\":-7}"]}"#,
    ),
    (
        r#"json_set('{"a":1}', 'b.c', 2)"#,
        r#"string "{\"a\":1,\"b\":\"2\"}""#,
    ),
    (
        r#"json_set('{"a":{"x":1}}', 'a.c', 2)"#,
        r#"string "{\"a\":{\"x\":1,\"c\":\"2\"}}""#,
    ),
    (
        r#"json_set('{"a":[1,2]}', 'a{0}', 9)"#,
        r#"string "{\"a\":[9,2]}""#,
    ),
    (
        r#"json_set('{"a":[1,2]}', 'a{}', 9)"#,
        r#"string "{\"a\":[9,9]}""#,
    ),
    (
        r#"json_set('{"a":[1,2]}', 'a{5}', 9)"#,
        r#"string "{\"a\":[1,2,9]}""#,
    ),
    (
        r#"json_set('{"a":[1,2]}', 'a', array(1))"#,
        r#"string "{\"a\":[1]}""#,
    ),
    (
        r#"json_set('{"a":{"b":1}}', 'a', '{"q":1}')"#,
        r#"string "{\"a\":\"{\\\"q\\\":1}\"}""#,
    ),
    (
        r#"json_append('{"a":[1]}', 'a', 'x', 'a', 'y')"#,
        r#"string "{\"a\":[1,\"x\",\"y\"]}""#,
    ),
    (
        r#"json_append('{"a":[1]}', 'a', array(2, 3))"#,
        r#"string "{\"a\":[1,[2,3]]}""#,
    ),
    (
        r#"json_append('{"a":[1]}', 'a', n)"#,
        r#"string {"each":["{\"a\":[1,5]}",null,"{\"a\":[1,-7]}"]}"#,
    ),
    (
        r#"json_append('{"a":{"b":[1]}}', 'a.b', 2)"#,
        r#"string "{\"a\":{\"b\":[1,2]}}""#,
    ),
    (
        r#"json_extend('{"a":[1]}', 'a', array(2, 3))"#,
        r#"string "{\"a\":[1,2,3]}""#,
    ),
    (
        r#"json_extend('{"a":[1]}', 'a', 'x')"#,
        r#"string "{\"a\":[1,\"x\"]}""#,
    ),
    (
        r#"json_extend('{"a":[1]}', 'a', '["x", {"b":1}]')"#,
        r#"string "{\"a\":[1,\"x\",{\"b\":1.0}]}""#,
    ),
    (
        r#"json_extend('{"a":[1]}', 'a', '[]')"#,
        r#"string "{\"a\":[1]}""#,
    ),
    (
        r#"json_extend('{"a":[1]}', 'a', true)"#,
        r#"string "{\"a\":[1,true]}""#,
    ),
    (
        r#"json_extend('{"a":[1]}', 'a', '[1.5, null, true]')"#,
        r#"string "{\"a\":[1,1.5,null,true]}""#,
    ),
    (
        r#"json_extend('{"a":[1]}', 'a', '[a b')"#,
        r#"string "{\"a\":[1,\"[a b\"]}""#,
    ),
    (r#"json_set('{"a":1}', 'a.b', 2)"#, r#"string "{\"a\":1}""#),
    (
        r#"json_set('{"a":1}', 'a.b', 2, 'c', true)"#,
        r#"string "{\"a\":1,\"c\":\"true\"}""#,
    ),
    (
        r#"json_set('{"a":[1]}', 'b{}', 2)"#,
        r#"string "{\"a\":[1]}""#,
    ),
    (
        r#"json_set('{"a":[1]}', 'b{0}', 2)"#,
        r#"string "{\"a\":[1]}""#,
    ),
    (
        r#"json_set('{"a":[1]}', 'a{}.b', 2)"#,
        r#"string "{\"a\":[1]}""#,
    ),
    (
        r#"json_set('{"a":null}', 'a', 2)"#,
        r#"string "{\"a\":\"2\"}""#,
    ),
    (
        r#"json_set('{"a":{}}', 'a.b.c', 2)"#,
        r#"string "{\"a\":{\"b\":\"2\"}}""#,
    ),
    (
        r#"json_set('{"a":1}', 'b', 2.5)"#,
        r#"string "{\"a\":1,\"b\":\"2.5\"}""#,
    ),
    (
        r#"json_set('{"a":1}', 'b', 'x')"#,
        r#"string "{\"a\":1,\"b\":\"x\"}""#,
    ),
    (
        r#"json_set('{"a":1}', 'b', array(1, 2))"#,
        r#"string "{\"a\":1,\"b\":\"[1, 2]\"}""#,
    ),
    ("json_set('[1,2]', '{0}', 3)", r#"string "[3,2]""#),
    ("json_set('[1,2]', 'a', 3)", r#"string "[1,2,3]""#),
    (
        r#"json_append('{"a":[1]}', 'a', true)"#,
        r#"string "{\"a\":[1,true]}""#,
    ),
    (
        r#"json_append('{"a":[1]}', 'a', 2.5)"#,
        r#"string "{\"a\":[1,2.5]}""#,
    ),
    (
        r#"json_append('{"a":[1]}', 'a', '{"b":1}')"#,
        r#"string "{\"a\":[1,\"{\\\"b\\\":1}\"]}""#,
    ),
    (
        r#"json_append('{"a":null}', 'a', 1)"#,
        r#"string "{\"a\":null}""#,
    ),
    (
        r#"json_extend('{"a":[1]}', 'a', '{"b":1}')"#,
        r#"string "{\"a\":[1,\"{\\\"b\\\":1}\"]}""#,
    ),
    (
        r#"json_extend('{"a":[1]}', 'a', '5')"#,
        r#"string "{\"a\":[1,\"5\"]}""#,
    ),
    (
        r#"json_extend('{"a":[1]}', 'a', array('x', k))"#,
        r#"string {"each":["{\"a\":[1,\"x\",\"blue\"]}","{\"a\":[1,\"x\",\"\"]}","{\"a\":[1,\"x\",null]}"]}"#,
    ),
    (
        r#"json_delete('{"a":1,"b":2}', 'a', n)"#,
        r#"string {"each":["{\"b\":2}",null,"{\"b\":2}"]}"#,
    ),
    (
        r#"json_delete('{"a":null}', 'a')"#,
        r#"string "{\"a\":null}""#,
    ),
    (
        r#"json_delete('{"a":[1,2,3]}', 'a{0,1}')"#,
        r#"string "{\"a\":[3]}""#,
    ),
    (
        r#"json_delete('{"a":[1,2,3,4]}', 'a{1:3}')"#,
        r#"string "{\"a\":[1,4]}""#,
    ),
    (
        r#"json_delete('{"a":[1,2,3]}', 'a{0}', 'a{0}')"#,
        r#"string "{\"a\":[3]}""#,
    ),
    (
        r#"json_delete('{"a":[1]}', 'a{1}')"#,
        r#"string "{\"a\":[1]}""#,
    ),
    (
        r#"json_set('{"a":{"b":1},"c":{"b":1}}', 'a.b', '5')"#,
        r#"string "{\"a\":{\"b\":\"5\"},\"c\":{\"b\":1}}""#,
    ),
    (
        r#"json_append('{"a":{"b":[1]},"c":{"b":[1]}}', 'a.b', '5')"#,
        r#"string "{\"a\":{\"b\":[1,\"5\"]},\"c\":{\"b\":[1]}}""#,
    ),
    (
        r#"json_set('{"a":{"x":{"b":1},"y":{"b":1}}}', 'a{}.b', '5')"#,
        r#"string "{\"a\":{\"x\":{\"b\":1},\"y\":{\"b\":1}}}""#,
    ),
    (
        r#"json_append('{"a":{"x":[1]}}', 'a{}', '5')"#,
        r#"string "{\"a\":{\"x\":[1]}}""#,
    ),
    (
        r#"json_append('{"a":[[1],[2]]}', 'a{}', '5')"#,
        r#"string "{\"a\":[[1,\"5\"],[2,\"5\"]]}""#,
    ),
    (
        r#"json_delete('{"a":{"x":{"b":1}}}', 'a{}.b')"#,
        r#"string "{\"a\":{\"x\":{}}}""#,
    ),
];

#[test]
fn calls_answer_as_in_opensearch() {
    calls(CALLS);
}
