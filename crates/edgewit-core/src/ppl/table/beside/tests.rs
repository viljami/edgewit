use rstest::rstest;

use crate::{mapping::FieldType, ppl::table::tests::check};

/// Commands on the five rows and what they show, as OpenSearch 3.10 answers them (ADR 0408 has the exceptions).
const SHOWN: &[(&str, &str)] = &[
    (
        "fillnull with 0 in n | fields id, n",
        "id,n [[1,5],[2,0],[3,7],[4,1],[5,9]]",
    ),
    (
        "fillnull with 0 in n, p | fields id, n, p",
        "id,n,p [[1,5,1.5],[2,0,2.25],[3,7,0.0],[4,1,4.0],[5,9,0.5]]",
    ),
    (
        "fillnull with 0 | fields id, n",
        "SemanticCheckException: fillnull failed: replacement value type INTEGER is not compatible with field 'b' (type: BOOLEAN). The replacement value type must match the field type.",
    ),
    (
        "fields n, p | fillnull with 0",
        "n,p [[5,1.5],[0,2.25],[7,0.0],[1,4.0],[9,0.5]]",
    ),
    (
        "fields n, p | fillnull with 0.5",
        "n,p [[5.0,1.5],[0.5,2.25],[7.0,0.5],[1.0,4.0],[9.0,0.5]]",
    ),
    (
        "fields n, p | fillnull with p in n",
        "n,p [[5.0,1.5],[2.25,2.25],[7.0,null],[1.0,4.0],[9.0,0.5]]",
    ),
    (
        "fields n, p | fillnull with p + 1 in n",
        "n,p [[5.0,1.5],[3.25,2.25],[7.0,null],[1.0,4.0],[9.0,0.5]]",
    ),
    (
        "fillnull with 'x' in n",
        "SemanticCheckException: fillnull failed: replacement value type CHAR is not compatible with field 'n' (type: BIGINT). The replacement value type must match the field type.",
    ),
    (
        "fields n, k, t | fillnull using n = 0, k = 'none', t = k",
        r#"n,k,t [[5,"red","GET /a?x=1 200"],[0,"blue","POST /b 404"],[7,"red","GET /c 500"],[1,"none","nothing here"],[9,"blue","blue"]]"#,
    ),
    (
        "fields n, k, t | fillnull using n = 0, n = 1",
        "IllegalArgumentException: The field list cannot be duplicated in fillnull",
    ),
    (
        "fields n, k, t | fillnull using zz = 1",
        r#"n,k,t [[5,"red","GET /a?x=1 200"],[null,"blue","POST /b 404"],[7,"red","GET /c 500"],[1,null,"nothing here"],[9,"blue",null]]"#,
    ),
    (
        "fields n, k, t | fillnull with 1 in zz",
        r#"n,k,t [[5,"red","GET /a?x=1 200"],[null,"blue","POST /b 404"],[7,"red","GET /c 500"],[1,null,"nothing here"],[9,"blue",null]]"#,
    ),
    (
        "fields k, t | fillnull value='-' k",
        r#"k,t [["red","GET /a?x=1 200"],["blue","POST /b 404"],["red","GET /c 500"],["-","nothing here"],["blue",null]]"#,
    ),
    (
        "fields k, t | fillnull value='-' k t",
        r#"k,t [["red","GET /a?x=1 200"],["blue","POST /b 404"],["red","GET /c 500"],["-","nothing here"],["blue","-"]]"#,
    ),
    (
        "fields k, t | fillnull value='-'",
        r#"k,t [["red","GET /a?x=1 200"],["blue","POST /b 404"],["red","GET /c 500"],["-","nothing here"],["blue","-"]]"#,
    ),
    (
        "fields k, t | fillnull value='-' k, t",
        r#"k,t [["red","GET /a?x=1 200"],["blue","POST /b 404"],["red","GET /c 500"],["-","nothing here"],["blue","-"]]"#,
    ),
    (
        "fields k, t, n | fillnull value='-'",
        "SemanticCheckException: fillnull failed: replacement value type CHAR is not compatible with field 'n' (type: BIGINT). The replacement value type must match the field type.",
    ),
    (
        "fields k, t, n | fillnull with '-'",
        "SemanticCheckException: fillnull failed: replacement value type CHAR is not compatible with field 'n' (type: BIGINT). The replacement value type must match the field type.",
    ),
    (
        "fields k, b | fillnull with true in b",
        r#"k,b [["red",true],["blue",false],["red",true],[null,true],["blue",false]]"#,
    ),
    (
        "fields k, ts | fillnull with 'a' in ts",
        r#"k,ts [["red","2024-01-01 10:00:00"],["blue","2024-01-02 10:00:00"],["red","2024-01-03 10:00:00"],[null,"2024-01-04 10:00:00"],["blue","2024-01-05 10:00:00"]]"#,
    ),
    (
        "fillnull with 1 in o.a | fields o.a, o",
        r#"o.a,o [[1,{"a":1,"c":"x"}],[2,{"a":2}],[1,{"c":"y"}],[1,null],[5,{"a":5,"c":"z"}]]"#,
    ),
    (
        "trendline sma(2, n) | fields id, n, n_trendline",
        "id,n,n_trendline [[1,5,null],[3,7,6.0],[4,1,4.0],[5,9,5.0]]",
    ),
    (
        "trendline sma(2, n) as a | fields id, n, a",
        "id,n,a [[1,5,null],[3,7,6.0],[4,1,4.0],[5,9,5.0]]",
    ),
    (
        "trendline sort - id sma(2, n) as a | fields id, a",
        "id,a [[5,null],[4,5.0],[3,4.0],[1,6.0]]",
    ),
    (
        "trendline wma(3, id) as w | fields id, w",
        "id,w [[1,null],[2,null],[3,2.3333333333333335],[4,3.3333333333333335],[5,4.333333333333333]]",
    ),
    (
        "trendline sma(1, id) as w | fields id, w",
        "id,w [[1,1.0],[2,2.0],[3,3.0],[4,4.0],[5,5.0]]",
    ),
    (
        "trendline sma(2, k) as w | fields id, w",
        "IllegalArgumentException: Trendline command requires field of number type, but got STRING for field 'k'",
    ),
    (
        "trendline sma(2, ts) as w | fields id, w",
        "IllegalArgumentException: Trendline command requires field of number type, but got TIMESTAMP for field 'ts'",
    ),
    (
        "trendline sma(2, zz) as w | fields id, w",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "trendline sma(2, id) as id | fields id, n",
        "id,n [[null,5],[1.5,null],[2.5,7],[3.5,1],[4.5,9]]",
    ),
    (
        "trendline sma(9, id) as w | fields id, w",
        "id,w [[1,null],[2,null],[3,null],[4,null],[5,null]]",
    ),
    (
        "trendline sma(2, id)",
        r#"p,b,t,id,k,n,o,ts,id_trendline [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00",null],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00",1.5],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00",2.5],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00",3.5],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00",4.5]]"#,
    ),
    (
        "fields id, n, p, k | addtotals",
        r#"id,n,p,k,Total [[1,5,1.5,"red",7.5],[2,null,2.25,"blue",null],[3,7,null,"red",null],[4,1,4.0,null,9.0],[5,9,0.5,"blue",14.5]]"#,
    ),
    (
        "fields id, n, p, k | addtotals n p",
        r#"id,n,p,k,Total [[1,5,1.5,"red",6.5],[2,null,2.25,"blue",null],[3,7,null,"red",null],[4,1,4.0,null,5.0],[5,9,0.5,"blue",9.5]]"#,
    ),
    (
        "fields id, n, p, k | addtotals n, p",
        r#"id,n,p,k,Total [[1,5,1.5,"red",6.5],[2,null,2.25,"blue",null],[3,7,null,"red",null],[4,1,4.0,null,5.0],[5,9,0.5,"blue",9.5]]"#,
    ),
    (
        "fields id, n, p, k | addtotals fieldname='s' n p",
        r#"id,n,p,k,s [[1,5,1.5,"red",6.5],[2,null,2.25,"blue",null],[3,7,null,"red",null],[4,1,4.0,null,5.0],[5,9,0.5,"blue",9.5]]"#,
    ),
    (
        "fields id, n, p, k | addtotals col=true row=false",
        r#"id,n,p,k [[1,5,1.5,"red"],[2,null,2.25,"blue"],[3,7,null,"red"],[4,1,4.0,null],[5,9,0.5,"blue"],[15,22,8.25,null]]"#,
    ),
    (
        "fields id, n, p, k | addtotals col=true",
        r#"id,n,p,k,Total [[1,5,1.5,"red",7.5],[2,null,2.25,"blue",null],[3,7,null,"red",null],[4,1,4.0,null,9.0],[5,9,0.5,"blue",14.5],[15,22,8.25,null,null]]"#,
    ),
    (
        "fields id, n, p, k | addtotals col=true labelfield='k' label='sum'",
        r#"id,n,p,k,Total [[1,5,1.5,"red",7.5],[2,null,2.25,"blue",null],[3,7,null,"red",null],[4,1,4.0,null,9.0],[5,9,0.5,"blue",14.5],[15,22,8.25,"sum",null]]"#,
    ),
    (
        "fields id, n, p, k | addtotals col=true labelfield='lab'",
        r#"id,n,p,k,Total,lab [[1,5,1.5,"red",7.5,null],[2,null,2.25,"blue",null,null],[3,7,null,"red",null,null],[4,1,4.0,null,9.0,null],[5,9,0.5,"blue",14.5,null],[15,22,8.25,null,null,"Total"]]"#,
    ),
    (
        "fields id, n, p, k | addtotals col=true labelfield='n'",
        r#"id,n,p,k,Total [[1,5,1.5,"red",7.5],[2,null,2.25,"blue",null],[3,7,null,"red",null],[4,1,4.0,null,9.0],[5,9,0.5,"blue",14.5],[15,22,8.25,null,null]]"#,
    ),
    (
        "fields id, n, p, k | addtotals row=false",
        r#"id,n,p,k [[1,5,1.5,"red"],[2,null,2.25,"blue"],[3,7,null,"red"],[4,1,4.0,null],[5,9,0.5,"blue"]]"#,
    ),
    (
        "fields id, n, p, k | addtotals k",
        r#"id,n,p,k [[1,5,1.5,"red"],[2,null,2.25,"blue"],[3,7,null,"red"],[4,1,4.0,null],[5,9,0.5,"blue"]]"#,
    ),
    (
        "fields id, n, p, k | addtotals zz",
        r#"id,n,p,k [[1,5,1.5,"red"],[2,null,2.25,"blue"],[3,7,null,"red"],[4,1,4.0,null],[5,9,0.5,"blue"]]"#,
    ),
    (
        "fields k | addtotals",
        r#"k [["red"],["blue"],["red"],[null],["blue"]]"#,
    ),
    (
        "fields id, n, p, k | addcoltotals",
        r#"id,n,p,k [[1,5,1.5,"red"],[2,null,2.25,"blue"],[3,7,null,"red"],[4,1,4.0,null],[5,9,0.5,"blue"],[15,22,8.25,null]]"#,
    ),
    (
        "fields id, n, p, k | addcoltotals n",
        r#"id,n,p,k [[1,5,1.5,"red"],[2,null,2.25,"blue"],[3,7,null,"red"],[4,1,4.0,null],[5,9,0.5,"blue"],[null,22,null,null]]"#,
    ),
    (
        "fields id, n, p, k | addcoltotals labelfield='k'",
        r#"id,n,p,k [[1,5,1.5,"red"],[2,null,2.25,"blue"],[3,7,null,"red"],[4,1,4.0,null],[5,9,0.5,"blue"],[15,22,8.25,"Total"]]"#,
    ),
    (
        "fields id, n, p, k | addcoltotals labelfield='k' label='all' n p",
        r#"id,n,p,k [[1,5,1.5,"red"],[2,null,2.25,"blue"],[3,7,null,"red"],[4,1,4.0,null],[5,9,0.5,"blue"],[null,22,8.25,"all"]]"#,
    ),
    (
        "fields id, n, p, k | addcoltotals n p labelfield='lab' label='Total of all'",
        r#"id,n,p,k,lab [[1,5,1.5,"red",null],[2,null,2.25,"blue",null],[3,7,null,"red",null],[4,1,4.0,null,null],[5,9,0.5,"blue",null],[null,22,8.25,null,"Total of all"]]"#,
    ),
    (
        "addtotals | fields id, Total",
        "id,Total [[1,8.5],[2,null],[3,null],[4,null],[5,19.5]]",
    ),
    (
        "fields id, n, k | sort - n | addcoltotals | head 2",
        r#"id,n,k [[5,9,"blue"],[3,7,"red"]]"#,
    ),
    (
        "fields id, n | addtotals fieldname='n'",
        "id,n,n0 [[1,5,6],[2,null,null],[3,7,10],[4,1,5],[5,9,14]]",
    ),
    (
        "fields id, k | eventstats count()",
        r#"id,k,count() [[1,"red",5],[2,"blue",5],[3,"red",5],[4,null,5],[5,"blue",5]]"#,
    ),
    (
        "fields id, k | eventstats count() as c by k",
        r#"id,k,c [[1,"red",2],[2,"blue",2],[3,"red",2],[4,null,1],[5,"blue",2]]"#,
    ),
    (
        "fields id, k, n | eventstats avg(n), sum(n) as s by k",
        r#"id,k,n,avg(n),s [[1,"red",5,6.0,12],[2,"blue",null,9.0,9],[3,"red",7,6.0,12],[4,null,1,1.0,1],[5,"blue",9,9.0,9]]"#,
    ),
    (
        "fields id, k, n | eventstats min(n), max(n), count(n), distinct_count(k), dc(n)",
        r#"id,k,n,min(n),max(n),count(n),distinct_count(k),dc(n) [[1,"red",5,1,9,4,2,4],[2,"blue",null,1,9,4,2,4],[3,"red",7,1,9,4,2,4],[4,null,1,1,9,4,2,4],[5,"blue",9,1,9,4,2,4]]"#,
    ),
    (
        "fields id, k, n | eventstats bucket_nullable=false count() as c by k",
        r#"id,k,n,c [[1,"red",5,2],[2,"blue",null,2],[3,"red",7,2],[4,null,1,null],[5,"blue",9,2]]"#,
    ),
    (
        "fields id, k, n | eventstats count() as c by span(id, 2)",
        r#"id,k,n,c [[1,"red",5,1],[2,"blue",null,2],[3,"red",7,2],[4,null,1,2],[5,"blue",9,2]]"#,
    ),
    (
        "fields id, k, n | eventstats count() as c by span(id, 2) as x, k",
        r#"id,k,n,c [[1,"red",5,1],[2,"blue",null,1],[3,"red",7,1],[4,null,1,1],[5,"blue",9,1]]"#,
    ),
    (
        "fields id, k, n | eventstats var_pop(n), stddev_samp(n), var_samp(n), stddev_pop(n)",
        r#"id,k,n,var_pop(n),stddev_samp(n),var_samp(n),stddev_pop(n) [[1,"red",5,8.75,3.415650255319866,11.666666666666666,2.958039891549808],[2,"blue",null,8.75,3.415650255319866,11.666666666666666,2.958039891549808],[3,"red",7,8.75,3.415650255319866,11.666666666666666,2.958039891549808],[4,null,1,8.75,3.415650255319866,11.666666666666666,2.958039891549808],[5,"blue",9,8.75,3.415650255319866,11.666666666666666,2.958039891549808]]"#,
    ),
    (
        "fields id, k | eventstats first(k), last(k)",
        "CalciteUnsupportedException: Unexpected window function: first",
    ),
    (
        "fields id, n | eventstats median(n), percentile(n, 50)",
        "CalciteUnsupportedException: Unexpected window function: median",
    ),
    (
        "fields id, n | eventstats count() as n",
        "id,n,n0 [[1,5,5],[2,null,5],[3,7,5],[4,1,5],[5,9,5]]",
    ),
    (
        "fields id, n | eventstats count() as id by n",
        "id,n,id0 [[1,5,1],[2,null,1],[3,7,1],[4,1,1],[5,9,1]]",
    ),
    (
        "fields id, n | eventstats avg(zz)",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "fields id, n | eventstats avg(n + 1) as a",
        "id,n,a [[1,5,6.5],[2,null,6.5],[3,7,6.5],[4,1,6.5],[5,9,6.5]]",
    ),
    (
        "sort - id | fields id, k | eventstats count() as c by k",
        r#"id,k,c [[5,"blue",2],[4,null,1],[3,"red",2],[2,"blue",2],[1,"red",2]]"#,
    ),
    (
        "fields id, k | eventstats sum(k)",
        r#"id,k,sum(k) [[1,"red",null],[2,"blue",null],[3,"red",null],[4,null,null],[5,"blue",null]]"#,
    ),
    (
        "addtotals col=true fieldname='s' labelfield='s' n p | fields id, s",
        "id,s [[1,6.5],[2,null],[3,null],[4,5.0],[5,9.5],[null,null]]",
    ),
    ("fields n | where n > 100 | addcoltotals", "n [[0]]"),
    (
        "fields n, p | addcoltotals labelfield='x' | addcoltotals labelfield='x'",
        r#"n,p,x [[5,1.5,null],[null,2.25,null],[7,null,null],[1,4.0,null],[9,0.5,null],[22,8.25,"Total"],[44,16.5,"Total"]]"#,
    ),
    (
        "trendline sma(2, n) wma(2, n) as w | fields id, n_trendline, w",
        "id,n_trendline,w [[1,null,null],[3,6.0,6.333333333333333],[4,4.0,3.0],[5,5.0,6.333333333333333]]",
    ),
    (
        "trendline sort - n sma(2, p) as w | fields id, n, w",
        "id,n,w [[2,null,null],[5,9,1.375],[1,5,1.0],[4,1,2.75]]",
    ),
    (
        "trendline sort n sma(2, id) as w | fields id, n, w",
        "id,n,w [[4,1,null],[1,5,2.5],[3,7,2.0],[5,9,4.0],[2,null,3.5]]",
    ),
    (
        "trendline sort n desc sma(2, id) as w | fields id, n, w",
        "id,n,w [[2,null,null],[5,9,3.5],[3,7,4.0],[1,5,2.0],[4,1,2.5]]",
    ),
    (
        "trendline sma(2, o.a) as w | fields id, w",
        "id,w [[1,null],[2,1.5],[5,3.5]]",
    ),
    (
        "fields id, k | fillnull using k = upper('x')",
        r#"id,k [[1,"red"],[2,"blue"],[3,"red"],[4,"X"],[5,"blue"]]"#,
    ),
    (
        "fields id, b | fillnull with 'x' in b",
        "SemanticCheckException: fillnull failed: replacement value type CHAR is not compatible with field 'b' (type: BOOLEAN). The replacement value type must match the field type.",
    ),
    (
        "fields id, o | fillnull with 'x' in o",
        "SemanticCheckException: fillnull failed: replacement value type CHAR is not compatible with field 'o' (type: MAP). The replacement value type must match the field type.",
    ),
    (
        "fields id, ts | fillnull with 1 in ts",
        "SemanticCheckException: fillnull failed: replacement value type INTEGER is not compatible with field 'ts' (type: VARCHAR). The replacement value type must match the field type.",
    ),
    (
        "fields id, n | fillnull with null in n",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (
        "fields id, n | fillnull with zz in n",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "eval x = null | fields id, x | fillnull with 1 in x",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (
        "stats count() as c by k | addcoltotals labelfield='k'",
        r#"c,k [[1,null],[2,"blue"],[2,"red"],[5,"Total"]]"#,
    ),
    (
        "stats count() as c by k | fillnull with 'none' in k",
        r#"c,k [[1,"none"],[2,"blue"],[2,"red"]]"#,
    ),
    (
        "stats count() as c by k | eventstats sum(c) as total | eval share = c * 100 / total",
        r#"c,k,total,share [[1,null,5,20],[2,"blue",5,40],[2,"red",5,40]]"#,
    ),
    (
        "addtotals n | fields Total",
        "Total [[5],[null],[7],[1],[9]]",
    ),
    (
        "addtotals o.a | fields Total",
        "Total [[1],[2],[null],[null],[5]]",
    ),
    (
        "addcoltotals | fields id, o.a",
        "id,o.a [[1,1],[2,2],[3,null],[4,null],[5,5],[15,8]]",
    ),
    (
        "eventstats sum(n) as s by id | fields id, s",
        "id,s [[1,5],[2,null],[3,7],[4,1],[5,9]]",
    ),
];

#[test]
fn the_rows_beside_each_other() {
    check(SHOWN);
}

#[rstest]
#[case::a_text(FieldType::Keyword, "CHAR")]
#[case::a_long(FieldType::Long, "BIGINT")]
#[case::a_short(FieldType::Short, "SMALLINT")]
#[case::a_byte(FieldType::Byte, "TINYINT")]
#[case::a_double(FieldType::Double, "DOUBLE")]
fn types_have_the_names_of_the_plugin(#[case] field: FieldType, #[case] expected: &str) {
    assert_eq!(super::sql_name(&field.into(), "CHAR"), expected);
}
