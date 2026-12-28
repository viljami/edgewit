use crate::sql::expression::tests::answers::calls;

/// Calls and what OpenSearch 3.10.1 answers.
const CALLS: &[(&str, &str)] = &[
    ("array(1, 2, 3)", "array [1,2,3]"),
    ("array(1, 'a')", r#"array ["1","a"]"#),
    ("array(1, 2.5)", "array [1.0,2.5]"),
    (
        "array(1, null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    ("array()", "array []"),
    ("array(true, false)", "array [true,false]"),
    ("array('a')", r#"array ["a"]"#),
    ("array(id, n)", r#"array {"each":[[1,5],[2,null],[3,-7]]}"#),
    (
        "array(array(1), array(2, 3))",
        "ExpressionEvaluationException: unsupported object class org.apache.calcite.avatica.util.ArrayImpl",
    ),
    (
        "array(1, true)",
        "ExpressionEvaluationException: Cannot resolve function: ARRAY, arguments: [INTEGER,BOOLEAN], caused by: fail to create array with fixed type: At line 0, column 0: Cannot infer return type for array; operand types: [INTEGER, BOOLEAN]",
    ),
    ("mvappend(1, 2)", "array [1,2]"),
    ("mvappend(1, 'a')", r#"array [1,"a"]"#),
    ("mvappend(array(1, 2), 3)", "array [1,2,3]"),
    ("mvappend(array(1, 2), array(3, 4), 5)", "array [1,2,3,4,5]"),
    (
        "mvappend(null, 1)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (
        "mvappend(null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    ("mvappend('a')", r#"array ["a"]"#),
    (
        "mvappend(id, n, null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    ("mvappend(n, id)", r#"array {"each":[[5,1],[2],[-7,3]]}"#),
    ("mvappend(n)", r#"array {"each":[[5],null,[-7]]}"#),
    (
        "mvappend(array(n, id), k)",
        r#"array {"each":[[5,1,"blue"],[2,""],[-7,3]]}"#,
    ),
    ("mvappend(1, 2.5)", "array [1.0,2.5]"),
    ("mvappend(array('a'), 1)", r#"array ["a",1]"#),
    ("mvappend(true, 'a')", r#"array [true,"a"]"#),
    ("mvappend(array())", "array null"),
    (
        "array(n, 1.5)",
        r#"array {"each":[[5.0,1.5],[null,1.5],[-7.0,1.5]]}"#,
    ),
    (
        "array(ts)",
        r#"array {"each":[["2024-01-02 03:04:05"],["2024-07-02 13:04:05.123"],[null]]}"#,
    ),
    (
        "array(ip)",
        r#"array {"each":[["10.1.1.1"],["192.168.0.1"],[null]]}"#,
    ),
    (
        "array(k, 1)",
        r#"array {"each":[["blue","1"],["","1"],[null,"1"]]}"#,
    ),
    ("array(2.0, 'a')", r#"array ["2.0","a"]"#),
    (
        "array(true, 'a')",
        "ExpressionEvaluationException: Cannot resolve function: ARRAY, arguments: [BOOLEAN,STRING], caused by: fail to create array with fixed type: At line 0, column 0: Cannot infer return type for array; operand types: [BOOLEAN, CHAR(1)]",
    ),
    (
        "array(n, 'a')",
        r#"array {"each":[["5","a"],[null,"a"],["-7","a"]]}"#,
    ),
    (
        "mvappend(array(1), k)",
        r#"array {"each":[[1,"blue"],[1,""],[1]]}"#,
    ),
    (
        "reduce(array(1), 0, a -> a)",
        "ExpressionEvaluationException: Cannot resolve function: REDUCE, arguments: [ARRAY,INTEGER,INTEGER], caused by: an expression for its values is missing",
    ),
    (
        "reduce(array(1), 0, (a, b, c) -> a)",
        "ExpressionEvaluationException: Cannot resolve function: REDUCE, arguments: [ARRAY,INTEGER,INTEGER], caused by: an expression for its values is missing",
    ),
    (
        "reduce(array(1), 0, (a, b) -> a + b, x -> x, x -> x)",
        "ExpressionEvaluationException: Cannot resolve function: REDUCE, arguments: [ARRAY,INTEGER,INTEGER,INTEGER,INTEGER], caused by: an expression for its values is missing",
    ),
    (
        "reduce(array(1), 0, (a, b) -> a + b, (x, y) -> x)",
        "ExpressionEvaluationException: Cannot resolve function: REDUCE, arguments: [ARRAY,INTEGER,INTEGER], caused by: the last argument is no expression of one value",
    ),
    (
        "filter(array(1), (a, b) -> a > 0)",
        "ExpressionEvaluationException: Cannot resolve function: FILTER, arguments: [ARRAY,INTEGER], caused by: an expression for its values is missing",
    ),
    (
        "transform(array(1), (a, b, c) -> a)",
        "ExpressionEvaluationException: Cannot resolve function: TRANSFORM, arguments: [ARRAY,INTEGER], caused by: an expression for its values is missing",
    ),
    ("exists(array(1), x -> x > 5)", "boolean false"),
    ("filter(array(1, 9), x -> x > 5)", "array [9]"),
    ("forall(array(1, 9), x -> x > 5)", "boolean false"),
    (
        "mvappend(tags, 'a')",
        r#"array {"each":[["x","y","a"],["z","a"],["a"]]}"#,
    ),
    (
        "array(0.25, true)",
        "ExpressionEvaluationException: Cannot resolve function: ARRAY, arguments: [DOUBLE,BOOLEAN], caused by: fail to create array with fixed type: At line 0, column 0: Cannot infer return type for array; operand types: [DECIMAL(3, 2), BOOLEAN]",
    ),
    (
        "array(12.5, true)",
        "ExpressionEvaluationException: Cannot resolve function: ARRAY, arguments: [DOUBLE,BOOLEAN], caused by: fail to create array with fixed type: At line 0, column 0: Cannot infer return type for array; operand types: [DECIMAL(3, 1), BOOLEAN]",
    ),
    (
        "array('ab', true)",
        "ExpressionEvaluationException: Cannot resolve function: ARRAY, arguments: [STRING,BOOLEAN], caused by: fail to create array with fixed type: At line 0, column 0: Cannot infer return type for array; operand types: [VARCHAR, BOOLEAN]",
    ),
    (
        "cast(array(1) as string)",
        "IllegalArgumentException: Cannot cast an array to STRING",
    ),
    (
        "array('a', true)",
        "ExpressionEvaluationException: Cannot resolve function: ARRAY, arguments: [STRING,BOOLEAN], caused by: fail to create array with fixed type: At line 0, column 0: Cannot infer return type for array; operand types: [CHAR(1), BOOLEAN]",
    ),
    (
        "array(true, 'abc', 1)",
        "ExpressionEvaluationException: Cannot resolve function: ARRAY, arguments: [BOOLEAN,STRING,INTEGER], caused by: fail to create array with fixed type: At line 0, column 0: Cannot infer return type for array; operand types: [BOOLEAN, VARCHAR, INTEGER]",
    ),
    (
        "array(1.0, 1.05, true)",
        "ExpressionEvaluationException: Cannot resolve function: ARRAY, arguments: [DOUBLE,DOUBLE,BOOLEAN], caused by: fail to create array with fixed type: At line 0, column 0: Cannot infer return type for array; operand types: [DECIMAL(2, 1), DECIMAL(3, 2), BOOLEAN]",
    ),
    (
        "array(100, -1.05, true)",
        "ExpressionEvaluationException: Cannot resolve function: ARRAY, arguments: [INTEGER,DOUBLE,BOOLEAN], caused by: fail to create array with fixed type: At line 0, column 0: Cannot infer return type for array; operand types: [INTEGER, DECIMAL(3, 2), BOOLEAN]",
    ),
];

#[test]
fn calls_answer_as_in_opensearch() {
    calls(CALLS);
}
