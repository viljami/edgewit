use crate::ppl::table::tests::check;

/// Queries and what OpenSearch 3.10 answers.
const CASES: &[(&str, &str)] = &[
    (
        r#"source=fx | fields id, k, n | xyseries id k in ("blue") n"#,
        "id,blue [[1,5],[2,null],[3,null]]",
    ),
    (
        "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries h s in (\"200\", \"500\") c",
        r#"h,200,500 [["a",9,1],["b",7,null]]"#,
    ),
    (
        "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries h s in (\"200\", \"500\") c, b",
        r#"h,c: 200,c: 500,b: 200,b: 500 [["a",9,1,50,10],["b",7,null,70,null]]"#,
    ),
    (
        "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries sep=\"-\" h s in (\"200\", \"500\") c, b",
        r#"h,c-200,c-500,b-200,b-500 [["a",9,1,50,10],["b",7,null,70,null]]"#,
    ),
    (
        "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries format=\"$AGG$_$VAL$\" h s in (\"200\", \"500\") c, b",
        r#"h,c_200,c_500,b_200,b_500 [["a",9,1,50,10],["b",7,null,70,null]]"#,
    ),
    (
        "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries format=\"x\" h s in (\"200\", \"500\") c, b",
        "IllegalArgumentException: xyseries produced duplicate output column name 'x'. Use a format template containing both $AGG$ and $VAL$ so column names are unique.",
    ),
    (
        "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries h s in (\"200\", \"500\") c b",
        r#"h,c: 200,c: 500,b: 200,b: 500 [["a",9,1,50,10],["b",7,null,70,null]]"#,
    ),
    (
        "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries h c in (\"5\", \"7\") b",
        r#"h,5,7 [["a",50,null],["b",null,70]]"#,
    ),
    (
        "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries h s in (\"200\") h",
        r#"h,200 [["a","a"],["b","b"]]"#,
    ),
    (
        "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries h s in (\"200\", \"200\") c",
        r#"h,200 [["a",9],["b",7]]"#,
    ),
    (
        "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\n,200,9,3' | xyseries h s in (\"200\") c",
        r#"h,200 [["a",5],["b",7],[null,9]]"#,
    ),
    (
        "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | stats sum(c) as c by h, s | xyseries h s in (\"200\", \"500\", \"404\") c",
        r#"h,200,500,404 [["a",14,1,null],["b",7,null,2]]"#,
    ),
];

/// Where Edgewit answers otherwise (ADR 0416).
const OWN: &[(&str, &str)] = &[(
    "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries zz s in (\"200\") c",
    "IllegalArgumentException: Field [zz] not found.",
)];

#[test]
fn the_commands_answer_as_opensearch_does() {
    check(CASES);
}

#[test]
fn some_answers_are_of_edgewit_alone() {
    check(OWN);
}
