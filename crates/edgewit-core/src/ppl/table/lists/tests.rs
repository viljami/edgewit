use crate::ppl::table::tests::check;

/// Queries and what they show, as OpenSearch 3.10 answers them (ADR 0414 has the exceptions).
const SHOWN: &[(&str, &str)] = &[
    (
        "source=events | mvcombine l | fields id",
        "SemanticCheckException: mvcombine target cannot be an array/multivalue type, but got: ANY ARRAY",
    ),
    (
        "source=events | fields k, l | head 2 | mvcombine l",
        "SemanticCheckException: mvcombine target cannot be an array/multivalue type, but got: ANY ARRAY",
    ),
    (
        "source=events | fields n, o | mvcombine n",
        r#"n,o [[[55],{"a":10}],[null,{"a":12}],[[-7],{"a":14}],[[100],{"a":16}],[[10],{"a":2}],[[20],{"a":4}],[[35],{"a":6}],[[40],{"a":8}]]"#,
    ),
    (
        "source=events | mvcombine zz",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=events | nomv zz",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=events | fields k | mvcombine k | nomv k",
        r#"k [["a\nb\na\nc\na\nb\nb"]]"#,
    ),
    (
        "source=events | fields n | mvcombine n | nomv n",
        r#"n [["10\n20\n35\n40\n55\n-7\n100"]]"#,
    ),
    (
        "source=events | fields k | mvcombine k | mvexpand k | head 2",
        r#"k [["a"],["b"]]"#,
    ),
    (
        "source=events | fields n | mvcombine n | expand n",
        "n [[10],[20],[35],[40],[55],[-7],[100]]",
    ),
    (
        "source=events | fields n | mvcombine n | expand n as m",
        "m [[10],[20],[35],[40],[55],[-7],[100]]",
    ),
    (
        "source=events | fields l | nomv l",
        r#"l [["{\"x\":0,\"y\":\"y0\"}\n{\"x\":1,\"y\":\"y1\"}"],["{\"x\":5,\"y\":\"y5\"}"],[""],[""],[""],[""],[""],[""]]"#,
    ),
    (
        "source=events | mvexpand l | fields id, l",
        r#"id,l [[1,{"x":0,"y":"y0"}],[1,{"x":1,"y":"y1"}],[2,{"x":5,"y":"y5"}]]"#,
    ),
    (
        "source=events | expand l | fields id, l, l.y | head 1",
        r#"id,l,l.y [[1,{"x":0,"y":"y0"},"y0"]]"#,
    ),
    (
        "source=events | fields id, l | expand l | fields id, l.y | head 1",
        r#"id,l.y [[1,"y0"]]"#,
    ),
    (
        "source=events | expand l as l | fields id | head 1",
        "id [[1]]",
    ),
    (
        "source=events | expand l as id | fields id | head 1",
        r#"id [[{"x":0,"y":"y0"}]]"#,
    ),
    (
        "source=events | mvexpand l.x | fields id",
        "id [[1],[2],[3],[4],[5],[6],[7],[8]]",
    ),
    (
        "source=events | fields id, k | where id < 3 | mvcombine nosuch delim='x'",
        "IllegalArgumentException: Field [nosuch] not found.",
    ),
    (
        "source=events | fields id, l | expand l",
        r#"id,l [[1,{"x":0,"y":"y0"}],[1,{"x":1,"y":"y1"}],[2,{"x":5,"y":"y5"}]]"#,
    ),
    (
        "source=events | fields id, l | expand l as z",
        r#"id,z [[1,{"x":0,"y":"y0"}],[1,{"x":1,"y":"y1"}],[2,{"x":5,"y":"y5"}]]"#,
    ),
    (
        "source=events | expand l | fields id, l.x",
        "id,l.x [[1,0],[1,0],[2,5]]",
    ),
    (
        "source=events | expand l as z | fields id, z",
        r#"id,z [[1,{"x":0,"y":"y0"}],[1,{"x":1,"y":"y1"}],[2,{"x":5,"y":"y5"}]]"#,
    ),
    (
        "source=events | expand zz",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=events | fields id, l | mvexpand l",
        r#"id,l [[1,{"x":0,"y":"y0"}],[1,{"x":1,"y":"y1"}],[2,{"x":5,"y":"y5"}]]"#,
    ),
    (
        "source=events | fields id, l | mvexpand l limit=1",
        r#"id,l [[1,{"x":0,"y":"y0"}],[2,{"x":5,"y":"y5"}]]"#,
    ),
    (
        "source=events | fields id, k | mvexpand k",
        r#"id,k [[1,"a"],[2,"b"],[3,"a"],[4,"c"],[5,null],[6,"a"],[7,"b"],[8,"b"]]"#,
    ),
    (
        "source=events | mvexpand zz",
        "SemanticCheckException: Field 'zz' not found in the schema",
    ),
    (
        "source=events | stats list(k) as l | expand l",
        r#"l [["a"],["b"],["a"],["c"],["a"],["b"],["b"]]"#,
    ),
    (
        "source=events | stats values(k) as l | mvexpand l",
        r#"l [["a"],["b"],["c"]]"#,
    ),
    (
        "source=events | fields k, h | mvcombine k",
        r#"k,h [[["b"],null],[["a","b","a"],"u"],[["a","c","b"],"v"]]"#,
    ),
    (
        "source=events | fields k, h | mvcombine k delim='-'",
        r#"k,h [[["b"],null],[["a","b","a"],"u"],[["a","c","b"],"v"]]"#,
    ),
    (
        "source=events | fields id | mvcombine id",
        "id [[[1,2,3,4,5,6,7,8]]]",
    ),
    (
        "source=events | fields k, h | nomv k",
        "ExpressionEvaluationException: ARRAY_COMPACT function expects {[ARRAY]}, but got [STRING]",
    ),
    (
        "source=events | expand l | sort id | head 3 | fields id, k",
        r#"id,k [[1,"a"],[1,"a"],[2,"b"]]"#,
    ),
    (
        "source=events as e | where id = 2 | expand e.l | fields id, l",
        r#"id,l [[2,{"x":5,"y":"y5"}]]"#,
    ),
    (
        "source=events as e | where id = 2 | expand e.l as x | fields id, x",
        r#"id,x [[2,{"x":5,"y":"y5"}]]"#,
    ),
    (
        "source=events | where id < 3 | stats list(k) as l | top l",
        r#"l,count [[["a","b"],1]]"#,
    ),
];

#[test]
fn lists_are_taken_apart_and_made() {
    check(SHOWN);
}

/// Commands on fields with several values, where OpenSearch 3.10 answers a 500 to all but the first two.
#[test]
fn each_value_counts() {
    check(&[
        ("source=events | top v", "v,count [[null,7],[3,1],[4,1]]"),
        (
            "source=events | where id > 6 | rare v by h",
            r#"h,v,count [[null,3,1],[null,4,1],["v",null,1]]"#,
        ),
        (
            "source=events | where id > 6 | fields v, h | mvcombine v",
            r#"v,h [[[3,4],null],[null,"v"]]"#,
        ),
        (
            "source=events | where id = 8 | fields v | eval w = v, x = v + 1",
            "v,w,x [[[3,4],[3,4],4]]",
        ),
    ]);
}
