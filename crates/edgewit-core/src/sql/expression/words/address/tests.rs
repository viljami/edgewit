use crate::sql::expression::tests::answers::calls;

/// Calls and what OpenSearch 3.10.1 answers.
const CALLS: &[(&str, &str)] = &[
    ("cidrmatch('10.1.2.3', '10.0.0.0/8')", "boolean true"),
    ("cidrmatch('11.1.2.3', '10.0.0.0/8')", "boolean false"),
    (
        "cidrmatch('x', '10.0.0.0/8')",
        "SemanticCheckException: IP address string 'x' is not valid. Error details: x IP Address error: validation options do not allow you to specify a non-segmented single value",
    ),
    (
        "cidrmatch('10.1.2.3', '10.0')",
        "SemanticCheckException: IP address range string '10.0' is not valid. Error details: 10.0 IP Address error: options do not allow IPv4 address with less than four segments",
    ),
    (
        "cidrmatch(ip, '10.0.0.0/8')",
        r#"boolean {"each":[true,false,null]}"#,
    ),
    ("cidrmatch('2001:db8::1', '2001:db8::/32')", "boolean true"),
    (
        "cidrmatch('10.1.2.3', '10.0.0.0/33')",
        "SemanticCheckException: IP address range string '10.0.0.0/33' is not valid. Error details: 10.0.0.0/33 IP Address error: the network prefix bit-length is negative or exceeds the address bit-length",
    ),
    ("cidrmatch('10.1.2.3', '10.1.2.9/24')", "boolean false"),
    ("cidrmatch('10.1.2.3', '::/0')", "boolean true"),
    ("cidrmatch('::ffff:10.1.2.3', '10.0.0.0/8')", "boolean true"),
    (
        "cidrmatch(ip, 'x')",
        "SemanticCheckException: IP address range string 'x' is not valid. Error details: x IP Address error: validation options do not allow you to specify a non-segmented single value",
    ),
    (
        "cidrmatch(id, '10.0.0.0/8')",
        "ExpressionEvaluationException: CIDRMATCH function expects {[IP,STRING]|[STRING,STRING]|[BINARY,STRING]}, but got [INTEGER,STRING]",
    ),
    (
        "cidrmatch(ip, 5)",
        "ExpressionEvaluationException: CIDRMATCH function expects {[IP,STRING]|[STRING,STRING]|[BINARY,STRING]}, but got [IP,INTEGER]",
    ),
    (
        "cidrmatch(k, '10.0.0.0/8')",
        "SemanticCheckException: IP address string 'blue' is not valid. Error details: blue IP Address error: validation options do not allow you to specify a non-segmented single value",
    ),
    (
        "cidrmatch('10.1.2.3', k)",
        "SemanticCheckException: IP address range string 'blue' is not valid. Error details: blue IP Address error: validation options do not allow you to specify a non-segmented single value",
    ),
    (
        "cidrmatch(ip)",
        "ExpressionEvaluationException: CIDRMATCH function expects {[IP,STRING]|[STRING,STRING]|[BINARY,STRING]}, but got [IP]",
    ),
    (
        "cidrmatch('1:2', '10.0.0.0/8')",
        "SemanticCheckException: IP address string '1:2' is not valid. Error details: 1:2 IP Address error: invalid address",
    ),
    (
        "cidrmatch('1.2.3.400', '10.0.0.0/8')",
        "SemanticCheckException: IP address string '1.2.3.400' is not valid. Error details: 1.2.3.400 IP Address error: IPv4 segment too large",
    ),
    (
        "cidrmatch('1.2.3.4.5', '10.0.0.0/8')",
        "SemanticCheckException: IP address string '1.2.3.4.5' is not valid. Error details: 1.2.3.4.5 IP Address error: IPv4 address has too many segments",
    ),
    (
        "cidrmatch('300.2.3.4', '10.0.0.0/8')",
        "SemanticCheckException: IP address string '300.2.3.4' is not valid. Error details: 300.2.3.4 IP Address error: IPv4 segment too large",
    ),
];

#[test]
fn calls_answer_as_in_opensearch() {
    calls(CALLS);
}
