use crate::sql::expression::tests::answers::calls;

/// Calls and what OpenSearch 3.10.1 answers.
const CALLS: &[(&str, &str)] = &[
    ("forall(array(1, 2, 3), x -> x > 0)", "boolean true"),
    ("forall(array(1, 2, 3), x -> x > 1)", "boolean false"),
    ("exists(array(1, 2, 3), x -> x > 2)", "boolean true"),
    ("filter(array(1, 2, 3), x -> x > 1)", "array [2,3]"),
    ("filter(array('a', 'b'), x -> x = 'a')", r#"array ["a"]"#),
    ("transform(array(1, 2, 3), x -> x + 1)", "array [2,3,4]"),
    (
        "transform(array(1, 2, 3), (x, i) -> x + i)",
        "array [1,3,5]",
    ),
    (
        "transform(array(1, 2, 3), x -> x + n)",
        r#"array {"each":[[6,7,8],null,[-6,-5,-4]]}"#,
    ),
    ("reduce(array(1, 2, 3), 0, (acc, x) -> acc + x)", "int 6"),
    (
        "reduce(array(1, 2, 3), 10, (acc, x) -> acc + x, acc -> acc * 10)",
        "int 160",
    ),
    (
        "reduce(array('a', 'b'), '', (acc, x) -> concat(acc, x))",
        r#"string "ab""#,
    ),
    (
        "reduce(array(1, 2, 3), 0.5, (acc, x) -> acc + x)",
        "double 6.5",
    ),
    (
        "transform(array('a', k), x -> upper(x))",
        r#"array {"each":[["A","BLUE"],["A",""],["A",null]]}"#,
    ),
    ("transform(array(1, 2), x -> x > 1)", "array [false,true]"),
    ("transform(array(1, 2), x -> x * 2.5)", "array [2.5,5.0]"),
    ("transform(array(1.5, 2), x -> x + 1)", "array [2.5,3.0]"),
    ("transform(array(1, 2), x -> x)", "array [1,2]"),
    ("transform(array(1, 2), x -> 5)", "array [5,5]"),
    ("transform(array(1, 2), x -> 'a')", r#"array ["a","a"]"#),
    ("transform(array(1, 2), id -> id + 1)", "array [2,3]"),
    (
        "transform(array(1, n), x -> x + 1)",
        r#"array {"each":[[2,6],[2,null],[2,-6]]}"#,
    ),
    ("transform(array('a','b'), x -> length(x))", "array [1,1]"),
    (
        "transform(array('ab','b'), (x, i) -> concat(x, 'z'))",
        r#"array ["abz","bz"]"#,
    ),
    (
        "transform(array(array(1)), x -> x)",
        "ExpressionEvaluationException: unsupported object class org.apache.calcite.avatica.util.ArrayImpl",
    ),
    (
        "transform(array(1, 2), x -> array_length(array(x)))",
        "array [1,1]",
    ),
    (
        "transform(array(3, 4), x -> if(x > 3, 'big', 'small'))",
        r#"array ["small","big"]"#,
    ),
    (
        "filter(array('ab', 'c'), x -> x like 'a%')",
        r#"array ["ab"]"#,
    ),
    (
        "filter(array('ab', 'c'), x -> length(x) = 1)",
        r#"array ["c"]"#,
    ),
    (
        "reduce(array(1, 2.5), 0, (acc, x) -> acc + x)",
        "double 3.5",
    ),
    (
        "reduce(array(1, 2), 0, (acc, x) -> acc + x, acc -> acc / 2)",
        "int 1",
    ),
    (
        "reduce(array(1, 2), 0, (acc, x) -> acc + x, acc -> acc > 2)",
        "boolean true",
    ),
    (
        "reduce(array(1, n), 0, (acc, x) -> acc + x)",
        r#"bigint {"each":[6,null,-6]}"#,
    ),
    (
        "reduce(array(1, 2), id, (acc, x) -> acc + x)",
        r#"int {"each":[4,5,6]}"#,
    ),
    (
        "reduce(array(1, 2), 0.0, (acc, x) -> acc * 2 + x)",
        "double 4.0",
    ),
    (
        "transform(array(true, false), x -> not x)",
        "array [false,true]",
    ),
    (
        "transform(split('a,b', ','), x -> concat(x, x))",
        r#"array ["aa","bb"]"#,
    ),
    (
        "transform(array(1, 2), (i, x) -> i * 10 + x)",
        "array [10,21]",
    ),
    (
        "reduce(split('a,b', ','), '', (acc, x) -> concat(acc, x, '!'))",
        r#"string "a!b!""#,
    ),
    (
        "reduce(array(1.5, 2.5), 0.0, (acc, x) -> acc + x)",
        "double 4.0",
    ),
    ("reduce(array(1, 2), 1, (acc, x) -> acc * x + 1)", "int 5"),
];

#[test]
fn calls_answer_as_in_opensearch() {
    calls(CALLS);
}
