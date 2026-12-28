use crate::sql::expression::tests::answers::calls;

/// Calls and what OpenSearch 3.10.1 answers.
const CALLS: &[(&str, &str)] = &[
    ("tonumber('4598')", "double 4598.0"),
    ("tonumber('4598.678')", "double 4598.678"),
    ("tonumber('FA34', 16)", "double 64052.0"),
    ("tonumber('0101', 2)", "double 5.0"),
    ("tonumber('x')", "double null"),
    (
        "tonumber('7', 40)",
        "IllegalArgumentException: Base has to be between 2 and 36.",
    ),
    ("tonumber('-12')", "double -12.0"),
    ("tonumber(' 12 ')", "double null"),
    (
        "tonumber(id)",
        "ExpressionEvaluationException: TONUMBER function expects {[STRING]|[STRING,INTEGER]}, but got [INTEGER]",
    ),
    ("tonumber('FF.8', 16)", "double null"),
    ("tonumber('')", "double null"),
    ("tonumber('+5')", "double 5.0"),
    ("tonumber('1e3')", "double null"),
    ("tonumber('1.5e3')", "double 1500.0"),
    ("tonumber('.5')", "double 0.5"),
    ("tonumber('1.5 ')", "double 1.5"),
    ("tonumber('1.5d')", "double 1.5"),
    ("tonumber('ZZ', 36)", "double 1295.0"),
    ("tonumber('zz', 36)", "double 1295.0"),
    ("tonumber('FFFFFFFFFFFFFFFFFF', 16)", "double -1.0"),
    ("tonumber('-FF', 16)", "double -255.0"),
    (
        "tonumber('5', '10')",
        "ExpressionEvaluationException: TONUMBER function expects {[STRING]|[STRING,INTEGER]}, but got [STRING,STRING]",
    ),
    ("tonumber(k)", "double null"),
    ("tonumber('99999999999999999999')", "double null"),
    (
        "tonumber('5', 10.0)",
        "ExpressionEvaluationException: TONUMBER function expects {[STRING]|[STRING,INTEGER]}, but got [STRING,DOUBLE]",
    ),
];

#[test]
fn calls_answer_as_in_opensearch() {
    calls(CALLS);
}
