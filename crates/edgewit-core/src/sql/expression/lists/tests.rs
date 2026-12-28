use crate::sql::expression::tests::answers::calls;

/// Calls and what OpenSearch 3.10.1 answers.
const CALLS: &[(&str, &str)] = &[
    ("array_length(array(1, 2, 3))", "int 3"),
    ("array_length(array())", "int 0"),
    (
        "array_length(id)",
        "ExpressionEvaluationException: ARRAY_LENGTH function expects {[ARRAY]}, but got [INTEGER]",
    ),
    (
        "array_length(null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (
        "array_length(tags)",
        "ExpressionEvaluationException: ARRAY_LENGTH function expects {[ARRAY]}, but got [STRING]",
    ),
    ("split('a b c', ' ')", r#"array ["a","b","c"]"#),
    ("split('abc', '')", r#"array ["a","b","c"]"#),
    ("split('a,b,,c', ',')", r#"array ["a","b","","c"]"#),
    ("split('', ',')", "array []"),
    (
        "split('abc')",
        "ExpressionEvaluationException: SPLIT function expects {[STRING,STRING]}, but got [STRING]",
    ),
    (
        "split(id, ',')",
        "ExpressionEvaluationException: SPLIT function expects {[STRING,STRING]}, but got [INTEGER,STRING]",
    ),
    (
        "split(null, ',')",
        "IllegalArgumentException: Field [null] not found.",
    ),
    ("split('a.b', '.')", r#"array ["a","b"]"#),
    ("mvjoin(array('a', 'b'), '-')", r#"string "a-b""#),
    (
        "mvjoin(array('a', null, 'b'), '-')",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (
        "mvjoin('a', '-')",
        "ExpressionEvaluationException: MVJOIN function expects {[ARRAY,STRING]|[ARRAY,STRING,STRING]}, but got [STRING,STRING]",
    ),
    (
        "mvjoin(tags, ',')",
        "ExpressionEvaluationException: MVJOIN function expects {[ARRAY,STRING]|[ARRAY,STRING,STRING]}, but got [STRING,STRING]",
    ),
    (
        "mvjoin(array('a'), null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    ("mvdedup(array(1, 2, 2, 3, 1))", "array [1,2,3]"),
    ("mvdedup(array('b', 'a', 'b'))", r#"array ["b","a"]"#),
    (
        "mvdedup(array(1, null, null))",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (
        "mvdedup('a')",
        "ExpressionEvaluationException: MVDEDUP function expects {[ARRAY]}, but got [STRING]",
    ),
    ("mvfind(array('apple', 'banana'), 'ban.*')", "int 1"),
    ("mvfind(array('apple', 'banana'), 'an')", "int 1"),
    ("mvfind(array('apple', 'banana'), 'zz')", "int null"),
    ("mvfind(array(1, 22), '2')", "int 1"),
    ("mvindex(array('a', 'b', 'c'), 0)", r#"string "a""#),
    ("mvindex(array('a', 'b', 'c'), 1, 2)", r#"array ["b","c"]"#),
    ("mvindex(array('a', 'b', 'c'), -1)", r#"string "c""#),
    (
        "mvindex(array('a', 'b', 'c'), -2, -1)",
        r#"array ["b","c"]"#,
    ),
    ("mvindex(array('a', 'b', 'c'), 5)", "string null"),
    ("mvindex(array('a', 'b', 'c'), 1, 9)", "array []"),
    ("mvindex(array('a', 'b', 'c'), 2, 1)", "array []"),
    (
        "mvindex(array('a', 'b', 'c'), 1.5)",
        "ExpressionEvaluationException: MVINDEX function expects {[ARRAY,INTEGER]|[ARRAY,INTEGER,INTEGER]}, but got [ARRAY,DOUBLE]",
    ),
    (
        "mvindex(array('a', 'b', 'c'), 'x')",
        "ExpressionEvaluationException: MVINDEX function expects {[ARRAY,INTEGER]|[ARRAY,INTEGER,INTEGER]}, but got [ARRAY,STRING]",
    ),
    (
        "mvzip(array('a', 'b'), array('x', 'y'))",
        r#"array ["a,x","b,y"]"#,
    ),
    (
        "mvzip(array('a', 'b'), array('x', 'y'), '|')",
        r#"array ["a|x","b|y"]"#,
    ),
    (
        "mvzip(array('a', 'b', 'c'), array(1, 2))",
        r#"array ["a,1","b,2"]"#,
    ),
    ("max(1, 3, 2)", "int 3"),
    ("min(1, 3, 2)", "int 1"),
    ("max(1, 'a', 2)", r#"string "a""#),
    ("min(1, 'a', 2)", "int 1"),
    ("max(id, n)", r#"bigint {"each":[5,2,3]}"#),
    ("max('b', 'a')", r#"string "b""#),
    ("max(1, 2.5)", "double 2.5"),
    (
        "max(1, null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    ("max(id)", r#"int {"each":[1,2,3]}"#),
    ("max(id, k)", r#"string {"each":["blue","",3]}"#),
    ("max(k, n)", r#"string {"each":["blue","",-7]}"#),
    ("max(true, 1)", "boolean true"),
    ("max(true, false)", "boolean true"),
    ("min(array(1), 2)", "int 2"),
    ("max(n)", r#"bigint {"each":[5,null,-7]}"#),
    ("max(n, n)", r#"bigint {"each":[5,null,-7]}"#),
    ("max()", "undefined null"),
    ("array_length(array(n, 1))", "int 2"),
    (
        "mvjoin(array('a', k, 'b'), '-')",
        r#"string {"each":["a-blue-b","a--b","a-b"]}"#,
    ),
    (
        "mvjoin(array('a', k, 'b'), '-', '?')",
        r#"string {"each":["a-blue-b","a--b","a-?-b"]}"#,
    ),
    ("mvjoin(array(k), k)", r#"string {"each":["blue","",null]}"#),
    ("mvjoin(array(), '-')", r#"string """#),
    (
        "mvdedup(array(n, n, 1))",
        r#"array {"each":[[5,1],[null,1],[-7,1]]}"#,
    ),
    ("mvdedup(array(1.0, 1, 2))", "array [1.0,2.0]"),
    ("mvdedup(array())", "array []"),
    ("mvfind(array(k, 'b'), 'b')", r#"int {"each":[0,1,1]}"#),
    (
        "mvfind(array('a', 'b'), k)",
        r#"int {"each":[null,0,null]}"#,
    ),
    ("mvfind(array(1.0, 2), '2.0')", "int 1"),
    (
        "mvfind(array('a'), 1)",
        "ExpressionEvaluationException: MVFIND function expects {[ARRAY,STRING]}, but got [ARRAY,INTEGER]",
    ),
    ("mvfind(array('a','B'), '(?i)b')", "int 1"),
    ("mvindex(array(1, 2, 3), id)", r#"int {"each":[2,3,null]}"#),
    ("mvindex(array(1, 2, 3), -9)", "int null"),
    ("mvindex(array(1, 2, 3), 0, 2)", "array [1,2,3]"),
    (
        "mvindex(array(1, 2, 3), 0, -9)",
        "IllegalArgumentException: fromIndex(0) > toIndex(-5)",
    ),
    ("mvindex(array(1, 2, 3), 3, 3)", "array []"),
    ("mvindex(array(1, 2.5), 0)", "double 1.0"),
    ("mvindex(array(true), 0)", "boolean true"),
    ("mvindex(array(), 0)", "string null"),
    (
        "mvzip(array(k, 'b'), array(n, 2))",
        r#"array {"each":[["blue,5","b,2"],[",","b,2"],[",-7","b,2"]]}"#,
    ),
    ("mvzip(array(), array(1))", "array []"),
    (
        "mvzip(array(1.0, 2), array(true, false), '')",
        r#"array ["1.0true","2.0false"]"#,
    ),
    (
        "mvzip(array(1), 2)",
        "ExpressionEvaluationException: MVZIP function expects {[ARRAY,ARRAY]|[ARRAY,ARRAY,STRING]}, but got [ARRAY,INTEGER]",
    ),
    (
        "mvzip(array(1))",
        "ExpressionEvaluationException: MVZIP function expects {[ARRAY,ARRAY]|[ARRAY,ARRAY,STRING]}, but got [ARRAY]",
    ),
    (
        "mvzip(array(1), array(2), 3)",
        "ExpressionEvaluationException: MVZIP function expects {[ARRAY,ARRAY]|[ARRAY,ARRAY,STRING]}, but got [ARRAY,ARRAY,INTEGER]",
    ),
    (
        "mvzip(array(1), array(2), k)",
        r#"array {"each":[["1blue2"],["12"],null]}"#,
    ),
    ("split(k, 'l')", r#"array {"each":[["b","ue"],[],null]}"#),
    ("split('aXbxc', 'x')", r#"array ["aXb","c"]"#),
    ("split('a--b--', '--')", r#"array ["a","b",""]"#),
    ("split('--a', '--')", r#"array ["","a"]"#),
    (r"split('ab\nc', '')", r#"array ["a","b","\\","n","c"]"#),
    ("split('é😀', '')", r#"array ["é","😀"]"#),
    ("split(k, k)", r#"array {"each":[["",""],[],null]}"#),
    (
        "split('abc', k)",
        r#"array {"each":[["abc"],["a","b","c"],null]}"#,
    ),
    ("mvfind(array(ts), '2024')", r#"int {"each":[0,0,null]}"#),
    ("mvjoin(split('a,b', ','), ';')", r#"string "a;b""#),
    (
        "mvjoin(array(ts), ';')",
        r#"string {"each":["2024-01-02 03:04:05","2024-07-02 13:04:05.123",""]}"#,
    ),
    (
        "mvzip(array(ts), array(1))",
        r#"array {"each":[["2024-01-02 03:04:05,1"],["2024-07-02 13:04:05.123,1"],[",1"]]}"#,
    ),
    ("mvdedup(split('b,a,b', ','))", r#"array ["b","a"]"#),
    ("mvindex(split('a,b,c', ','), 1)", r#"string "b""#),
    ("array_length(split(k, 'l'))", r#"int {"each":[2,0,null]}"#),
    ("min('b', 'a', 1)", "int 1"),
    ("max(2.0, 2)", "double 2.0"),
    ("max(1, 'z', 'y')", r#"string "z""#),
];

#[test]
fn calls_answer_as_in_opensearch() {
    calls(CALLS);
}
