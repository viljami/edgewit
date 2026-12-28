use crate::ppl::table::tests::check;

/// Queries and what OpenSearch 3.10 answers.
const CASES: &[(&str, &str)] = &[
    ("makeresults | eval x = 1 | fields x", "x [[1]]"),
    (
        "makeresults count=3 | eval x = 1 | fields x",
        "x [[1],[1],[1]]",
    ),
    (
        "| makeresults count=2 | eval x = 1 | fields x",
        "x [[1],[1]]",
    ),
    ("makeresults count=0", "@timestamp []"),
    ("makeresults count=-2", "@timestamp []"),
    (
        "makeresults count=5001",
        "SyntaxCheckException: makeresults count must not exceed 5000",
    ),
    (
        "makeresults count=99999999999",
        r#"SyntaxCheckException: makeresults count "99999999999" is not a valid integer within the allowed range"#,
    ),
    (
        "makeresults | eval t = typeof(@timestamp) | fields t",
        r#"t [["TIMESTAMP"]]"#,
    ),
    (
        "makeresults format=json",
        "SyntaxCheckException: makeresults format and data must be provided together",
    ),
    (
        "makeresults data='[]'",
        "SyntaxCheckException: makeresults format and data must be provided together",
    ),
    ("makeresults format=json data='[]'", "@timestamp []"),
    (
        r#"makeresults format=json data='[{"a":1,"b":"x"},{"a":"z","c":[1,{"q":2}]}]' | fields - @timestamp"#,
        r#"a,b,c [["1","x",null],["z",null,"[1,{\"q\":2}]"]]"#,
    ),
    (
        r#"makeresults format=json data='[{"a":1},{"a":2}]' | stats sum(a), count(@timestamp)"#,
        "sum(a),count(@timestamp) [[3,2]]",
    ),
    (
        r#"makeresults format=json data='[{"a":null}]'"#,
        "SyntaxCheckException: makeresults column 'a' has only null values; provide at least one non-null value so its type can be determined",
    ),
    (
        "makeresults format=json data='[1]'",
        "SyntaxCheckException: makeresults JSON data must be an array of objects",
    ),
    (
        r#"makeresults format=json data='{"a":1}'"#,
        "SyntaxCheckException: makeresults JSON data must be an array of objects",
    ),
    (
        r#"makeresults format=json data='[{"a":12345678901234567890}]' | fields a"#,
        r#"a [["12345678901234567890"]]"#,
    ),
    (
        r#"makeresults format=json data='[{"@timestamp":"x","a":1}]'"#,
        r#"@timestamp,a [["x",1]]"#,
    ),
    (
        r#"makeresults format=json data='[{"a":{"b":1}}]' | fields a"#,
        r#"a [["{\"b\":1}"]]"#,
    ),
    (r"makeresults format=csv data='a,b\n1,2'", r"a,b\n1,2 []"),
    (
        "makeresults format=csv data='a,a,a\n1,2,3'",
        r#"a,a0,a1 [["1","2","3"]]"#,
    ),
    (
        "makeresults format=csv data='a\n1,2'",
        "SyntaxCheckException: makeresults CSV row has more columns than the header: 1,2",
    ),
    (
        "makeresults format=csv data='a:int\nx'",
        r#"SyntaxCheckException: makeresults cannot parse "x" as INTEGER"#,
    ),
    (
        "makeresults format=csv data='a:boolean\nx'",
        r#"SyntaxCheckException: makeresults cannot parse "x" as boolean; expected true or false"#,
    ),
    (
        "makeresults format=csv data='a:date\nx'",
        "SyntaxCheckException: makeresults inline type 'date' is not yet supported; use string and cast",
    ),
    ("makeresults format=csv data='a:zz\nx'", r#"a:zz [["x"]]"#),
    (
        "makeresults format=csv data=''",
        "SyntaxCheckException: makeresults CSV data must start with a header line",
    ),
    (
        "makeresults format=csv data=',b\n1,2'",
        "SyntaxCheckException: makeresults CSV header has a blank column name: ,b",
    ),
    (
        "makeresults format=csv data='a\n\"x'",
        r#"SyntaxCheckException: makeresults CSV data has an unterminated quoted field: "x"#,
    ),
    ("makeresults format=csv data='a'", "a []"),
    (
        "makeresults count=2 format=csv data='a\n1' ",
        r#"a [["1"]]"#,
    ),
    (
        "makeresults count=2 | streamstats count() as c | eval y = c * 2 | fields c, y",
        "c,y [[1,2],[2,4]]",
    ),
    (
        r#"makeresults format=json data='[{"a":1,"b":"x"},{"a":3,"b":"y"},{"a":3,"b":"z"}]' | stats count() as c by a | sort - a"#,
        "c,a [[2,3],[1,1]]",
    ),
    (
        r#"makeresults format=json data='[{"a":1,"b":"x"}]' | where a > 0 | head 1 | fields b"#,
        r#"b [["x"]]"#,
    ),
    (
        "makeresults count=10000 | stats count()",
        "SyntaxCheckException: makeresults count must not exceed 5000",
    ),
    (
        "makeresults count=10001 | stats count()",
        "SyntaxCheckException: makeresults count must not exceed 5000",
    ),
    (
        "makeresults count=2147483648",
        r#"SyntaxCheckException: makeresults count "2147483648" is not a valid integer within the allowed range"#,
    ),
    (
        "makeresults format=csv data='a:string,b:int\nx,1'",
        r#"a,b [["x",1]]"#,
    ),
    ("makeresults format=csv data=':int\n1'", r#":int [["1"]]"#),
    (
        "makeresults format=csv data='a,a,a\n1,2,3'",
        r#"a,a0,a1 [["1","2","3"]]"#,
    ),
    (
        r#"makeresults format=json data='[{"a":1.5},{"a":2}]' | fields a"#,
        "a [[1.5],[2.0]]",
    ),
    (
        r#"makeresults format=json data='[{"a":"x"},{"a":2}]' | fields a"#,
        r#"a [["x"],["2"]]"#,
    ),
    (
        r#"makeresults format=json data='[{"a":{"b":true}},{"a":null},{"a":false}]' | fields a"#,
        r#"a [["{\"b\":true}"],[null],["false"]]"#,
    ),
];

/// Where Edgewit answers otherwise (ADR 0416).
const OWN: &[(&str, &str)] = &[
    (
        r#"makeresults format=json data='[{"a":1,"b":"x"},{"a":2.5,"c":true}]' | fields a, b, c"#,
        r#"a,b,c [[1.0,"x",null],[2.5,null,true]]"#,
    ),
    (
        r#"makeresults format=json data='[{"a":1}'"#,
        "SyntaxCheckException: makeresults data is not valid JSON: EOF while parsing a list at line 1 column 8",
    ),
    (
        "makeresults format=csv data='a:int,b:double,c:boolean,d,e:long,f:float\n1,2.5,TRUE,x,5,1.1\n2,,false,\"a, \"\"q\"\"\",,'",
        r#"a,b,c,d,e,f [[1,2.5,true,"x",5,1.1],[2,null,false,"a, \"q\"",null,null]]"#,
    ),
    (
        "makeresults format=csv data='a,b\n1'",
        r#"a,b [["1",null]]"#,
    ),
    (
        "makeresults count=2 count=3 | stats count()",
        "count() [[3]]",
    ),
    ("makeresults count=5000 | stats count()", "count() [[5000]]"),
];

#[test]
fn the_commands_answer_as_opensearch_does() {
    check(CASES);
}

#[test]
fn some_answers_are_of_edgewit_alone() {
    check(OWN);
}
