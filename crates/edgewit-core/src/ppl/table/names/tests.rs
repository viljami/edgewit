use rstest::rstest;

use crate::ppl::table::tests::check;

/// Commands on the five rows and what they show, as OpenSearch 3.10 answers them (ADR 0408 has the exceptions).
const SHOWN: &[(&str, &str)] = &[
    (
        "table id n k",
        r#"id,n,k [[1,5,"red"],[2,null,"blue"],[3,7,"red"],[4,1,null],[5,9,"blue"]]"#,
    ),
    (
        "table id, n, k",
        r#"id,n,k [[1,5,"red"],[2,null,"blue"],[3,7,"red"],[4,1,null],[5,9,"blue"]]"#,
    ),
    (
        "table id, n k",
        r#"id,n,k [[1,5,"red"],[2,null,"blue"],[3,7,"red"],[4,1,null],[5,9,"blue"]]"#,
    ),
    ("fields id n", "id,n [[1,5],[2,null],[3,7],[4,1],[5,9]]"),
    (
        "table - n",
        r#"p,b,t,id,k,o,ts [[1.5,true,"GET /a?x=1 200",1,"red",{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "fields - n p",
        r#"b,t,id,k,o,ts [[true,"GET /a?x=1 200",1,"red",{"a":1,"c":"x"},"2024-01-01 10:00:00"],[false,"POST /b 404",2,"blue",{"a":2},"2024-01-02 10:00:00"],[null,"GET /c 500",3,"red",{"c":"y"},"2024-01-03 10:00:00"],[true,"nothing here",4,null,null,"2024-01-04 10:00:00"],[false,null,5,"blue",{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    ("table + id n", "id,n [[1,5],[2,null],[3,7],[4,1],[5,9]]"),
    (
        "fields o*",
        r#"o,o.a,o.c [[{"a":1,"c":"x"},1,"x"],[{"a":2},2,null],[{"c":"y"},null,"y"],[null,null,null],[{"a":5,"c":"z"},5,"z"]]"#,
    ),
    (
        "fields *",
        r#"p,b,t,id,k,n,o,ts [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "fields - *",
        "IllegalArgumentException: Invalid field exclusion: operation would exclude all fields from the result set",
    ),
    (
        "fields zz*",
        "IllegalArgumentException: wildcard pattern [zz*] matches no fields",
    ),
    (
        "fields - zz*",
        "IllegalArgumentException: wildcard pattern [zz*] matches no fields",
    ),
    (
        "fields - o*",
        r#"p,b,t,id,k,n,ts [[1.5,true,"GET /a?x=1 200",1,"red",5,"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,"2024-01-05 10:00:00"]]"#,
    ),
    (
        "fields *s, id",
        r#"ts,id [["2024-01-01 10:00:00",1],["2024-01-02 10:00:00",2],["2024-01-03 10:00:00",3],["2024-01-04 10:00:00",4],["2024-01-05 10:00:00",5]]"#,
    ),
    ("fields id, i*", "id [[1],[2],[3],[4],[5]]"),
    (
        "fields `o.a`, id",
        "o.a,id [[1,1],[2,2],[null,3],[null,4],[5,5]]",
    ),
    (
        "fields - id, zz",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    ("fields id, id", "id [[1],[2],[3],[4],[5]]"),
    (
        "fields - _id",
        r#"p,b,t,id,k,n,o,ts [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "fields - o.a, o.c",
        r#"p,b,t,id,k,n,o,ts [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "fields - o.a",
        r#"p,b,t,id,k,n,o,ts [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "fields - o",
        r#"p,b,t,id,k,n,o.a,o.c,ts [[1.5,true,"GET /a?x=1 200",1,"red",5,1,"x","2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,2,null,"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,null,"y","2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,5,"z","2024-01-05 10:00:00"]]"#,
    ),
    (
        "fields - id, n, p, k, t, ts, b, o",
        r#"o.a,o.c [[1,"x"],[2,null],[null,"y"],[null,null],[5,"z"]]"#,
    ),
    (
        "rename n as m, m as q | fields id, q",
        "id,q [[1,5],[2,null],[3,7],[4,1],[5,9]]",
    ),
    (
        "rename o* as x* | fields x*",
        r#"x,x.a,x.c [[{"a":1,"c":"x"},1,"x"],[{"a":2},2,null],[{"c":"y"},null,"y"],[null,null,null],[{"a":5,"c":"z"},5,"z"]]"#,
    ),
    (
        "rename * as x_*",
        r#"x_p,x_b,x_t,x_id,x_k,x_n,x_o,x_ts [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "rename *s as *z | fields tz",
        r#"tz [["2024-01-01 10:00:00"],["2024-01-02 10:00:00"],["2024-01-03 10:00:00"],["2024-01-04 10:00:00"],["2024-01-05 10:00:00"]]"#,
    ),
    ("rename k* as * | fields id", "id [[1],[2],[3],[4],[5]]"),
    (
        "rename zz* as y*",
        r#"p,b,t,id,k,n,o,ts [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "rename zz as y",
        r#"p,b,t,id,k,n,o,ts [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "rename zz as n | fields id, p",
        "id,p [[1,1.5],[2,2.25],[3,null],[4,4.0],[5,0.5]]",
    ),
    (
        "rename n as p | fields id, p",
        "id,p [[1,5],[2,null],[3,7],[4,1],[5,9]]",
    ),
    (
        "rename * as a",
        "SemanticCheckException: Source and target patterns have different wildcard counts",
    ),
    (
        "rename t* as *x*",
        "SemanticCheckException: Source and target patterns have different wildcard counts",
    ),
    (
        "flatten o | fields id, a, c",
        r#"id,a,c [[1,1,"x"],[2,2,null],[3,null,"y"],[4,null,null],[5,5,"z"]]"#,
    ),
    (
        "flatten o",
        r#"p,b,t,id,k,n,o,ts,a,c [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00",1,"x"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00",2,null],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00",null,"y"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00",null,null],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00",5,"z"]]"#,
    ),
    (
        "flatten o as (x, y) | fields x, y",
        r#"x,y [[1,"x"],[2,null],[null,"y"],[null,null],[5,"z"]]"#,
    ),
    (
        "flatten o as (x) | fields x",
        "IllegalArgumentException: The number of aliases has to match the number of flattened fields. Expected 2 (o.a, o.c), got 1 (x)",
    ),
    (
        "flatten n",
        r#"p,b,t,id,k,n,o,ts [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "flatten zz",
        r#"p,b,t,id,k,n,o,ts [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "fields id, o | flatten o",
        r#"id,o [[1,{"a":1,"c":"x"}],[2,{"a":2}],[3,{"c":"y"}],[4,null],[5,{"a":5,"c":"z"}]]"#,
    ),
    (
        "fields id, o.a | flatten o",
        "id,o.a,a [[1,1,1],[2,2,2],[3,null,null],[4,null,null],[5,5,5]]",
    ),
    (
        "fields id, k | transpose",
        r#"column,row 1,row 2,row 3,row 4,row 5 [["id","1","2","3","4","5"],["k","red","blue","red",null,"blue"]]"#,
    ),
    (
        "fields id, k | transpose 3",
        r#"column,row 1,row 2,row 3 [["id","1","2","3"],["k","red","blue","red"]]"#,
    ),
    (
        "fields id, k | transpose 3 column_name='f'",
        r#"f,row 1,row 2,row 3 [["id","1","2","3"],["k","red","blue","red"]]"#,
    ),
    (
        "fields id, k | transpose column_name='f' 2",
        r#"f,row 1,row 2 [["id","1","2"],["k","red","blue"]]"#,
    ),
    (
        "fields id, k | transpose 0",
        "IllegalArgumentException: maxRows must be positive",
    ),
    (
        "fields id, p, b, ts | transpose 2",
        r#"column,row 1,row 2 [["p","1.5","2.25"],["b","TRUE","FALSE"],["id","1","2"],["ts","2024-01-01 10:00:00","2024-01-02 10:00:00"]]"#,
    ),
    (
        "fields o | transpose 2",
        "IllegalArgumentException: Cannot transpose the object [o]",
    ),
    (
        "transpose 1",
        "IllegalArgumentException: Cannot transpose the object [o]",
    ),
    (
        "fields id, k | transpose -1",
        "IllegalArgumentException: maxRows must be positive",
    ),
    (
        "rename t as a, k as b | rename a as c, zz as b | fields c",
        r#"c [["GET /a?x=1 200"],["POST /b 404"],["GET /c 500"],["nothing here"],[null]]"#,
    ),
    (
        "rename t as a, k as b | rename a* as b* | fields id, b",
        r#"id,b [[1,"GET /a?x=1 200"],[2,"POST /b 404"],[3,"GET /c 500"],[4,"nothing here"],[5,null]]"#,
    ),
    (
        "rename o.a as x | fields x, o",
        r#"x,o [[1,{"a":1,"c":"x"}],[2,{"a":2}],[null,{"c":"y"}],[null,null],[5,{"a":5,"c":"z"}]]"#,
    ),
    (
        "rename o as x | fields x, x.a",
        r#"x,x.a [[{"a":1,"c":"x"},1],[{"a":2},2],[{"c":"y"},null],[null,null],[{"a":5,"c":"z"},5]]"#,
    ),
    (
        "rename o as x | fields x, o.a",
        r#"x,o.a [[{"a":1,"c":"x"},1],[{"a":2},2],[{"c":"y"},null],[null,null],[{"a":5,"c":"z"},5]]"#,
    ),
    (
        "rename _id as x | fields id, x",
        r#"id,x [[1,"1"],[2,"2"],[3,"3"],[4,"4"],[5,"5"]]"#,
    ),
    (
        "rename t** as x** | fields id",
        "IllegalArgumentException: Consecutive wildcards in pattern are not supported",
    ),
    (
        "rename n as `new name` | fields `new name`",
        "new name [[5],[null],[7],[1],[9]]",
    ),
    (
        "rename n as m k as q | fields m, q",
        r#"m,q [[5,"red"],[null,"blue"],[7,"red"],[1,null],[9,"blue"]]"#,
    ),
    (
        "rename id as n, n as id | fields id, n",
        "IllegalArgumentException: Field [n] not found.",
    ),
    (
        "rename k as k | fields k",
        r#"k [["red"],["blue"],["red"],[null],["blue"]]"#,
    ),
    (
        "fields k, *",
        r#"k,p,b,t,id,n,o,o.a,o.c,ts [["red",1.5,true,"GET /a?x=1 200",1,5,{"a":1,"c":"x"},1,"x","2024-01-01 10:00:00"],["blue",2.25,false,"POST /b 404",2,null,{"a":2},2,null,"2024-01-02 10:00:00"],["red",null,null,"GET /c 500",3,7,{"c":"y"},null,"y","2024-01-03 10:00:00"],[null,4.0,true,"nothing here",4,1,null,null,null,"2024-01-04 10:00:00"],["blue",0.5,false,null,5,9,{"a":5,"c":"z"},5,"z","2024-01-05 10:00:00"]]"#,
    ),
    (
        "fields - k | fields k",
        "IllegalArgumentException: Field [k] not found.",
    ),
    (
        "fields - t* | fields t",
        "IllegalArgumentException: Field [t] not found.",
    ),
    (
        "fields t *d",
        r#"t,id [["GET /a?x=1 200",1],["POST /b 404",2],["GET /c 500",3],["nothing here",4],[null,5]]"#,
    ),
    (
        "fields *o*, id",
        r#"o,o.a,o.c,id [[{"a":1,"c":"x"},1,"x",1],[{"a":2},2,null,2],[{"c":"y"},null,"y",3],[null,null,null,4],[{"a":5,"c":"z"},5,"z",5]]"#,
    ),
    (
        "fields `k*`",
        r#"k [["red"],["blue"],["red"],[null],["blue"]]"#,
    ),
    (
        "fields - k, o* id",
        r#"p,b,t,n,ts [[1.5,true,"GET /a?x=1 200",5,"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",null,"2024-01-02 10:00:00"],[null,null,"GET /c 500",7,"2024-01-03 10:00:00"],[4.0,true,"nothing here",1,"2024-01-04 10:00:00"],[0.5,false,null,9,"2024-01-05 10:00:00"]]"#,
    ),
    (
        "rename n as `m`, `k` as z | fields m, z",
        r#"m,z [[5,"red"],[null,"blue"],[7,"red"],[1,null],[9,"blue"]]"#,
    ),
    ("flatten o.a | fields id", "id [[1],[2],[3],[4],[5]]"),
    ("table id, n | where n > 1 | stats count()", "count() [[3]]"),
    (
        "rename n* as m* | stats sum(m) as s by k",
        r#"s,k [[1,null],[9,"blue"],[12,"red"]]"#,
    ),
    ("rename zz as y | stats count()", "count() [[5]]"),
    (
        "rename o as x | fields x.a, o.a",
        "x.a,o.a [[1,1],[2,2],[null,null],[null,null],[5,5]]",
    ),
    (
        "rename o as x | flatten x",
        r#"p,b,t,id,k,n,x,ts,a,c [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00",1,"x"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00",2,null],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00",null,"y"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00",null,null],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00",5,"z"]]"#,
    ),
];

#[test]
fn the_columns_after_a_command() {
    check(SHOWN);
}

#[rstest]
#[case::one("a*", "b*", "axy", Some("bxy"))]
#[case::at_the_end("*y", "z*", "axy", Some("zax"))]
#[case::two("*x*", "*-*!", "axy", Some("a-y!"))]
#[case::the_last_place("*x*", "*-*", "axbxc", Some("axb-c"))]
#[case::three("*b*d*", "*1*2*", "abcde", Some("a1c2e"))]
#[case::another_start("a*", "b*", "xa", None)]
#[case::another_end("a*y", "b*", "axz", None)]
#[case::without_the_middle("*x*", "*-*", "abc", None)]
fn a_star_stands_for_a_part_of_a_name(
    #[case] from: &str,
    #[case] to: &str,
    #[case] name: &str,
    #[case] expected: Option<&str>,
) {
    assert_eq!(super::renamed(from, to, name).as_deref(), expected);
}
