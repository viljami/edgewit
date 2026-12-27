use crate::ppl::table::tests::check;

/// Lookups and what they show, as OpenSearch 3.10 answers them, but for the order of the rows (ADR 0409).
const SHOWN: &[(&str, &str)] = &[
    (
        "source=rows | fields id, k | lookup colors k",
        r#"k,hex,id,n,w [["red","f00",1,100,1.5],["red","e00",2,101,null],["blue",null,null,null,null],["red","f00",1,100,1.5],["red","e00",2,101,null],[null,null,null,null,null],["blue",null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors k",
        r#"k,hex,id,n,w [["red","f00",1,100,1.5],["red","e00",2,101,null],["blue",null,null,null,null],["red","f00",1,100,1.5],["red","e00",2,101,null],[null,null,null,null,null],["blue",null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors k replace n",
        r#"id,k,n [[1,"red",100],[1,"red",101],[2,"blue",null],[3,"red",100],[3,"red",101],[4,null,null],[5,"blue",null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors k append n",
        r#"id,k,n [[1,"red",5],[1,"red",5],[2,"blue",null],[3,"red",7],[3,"red",7],[4,null,1],[5,"blue",9]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors k output n",
        r#"id,k,n [[1,"red",100],[1,"red",101],[2,"blue",null],[3,"red",100],[3,"red",101],[4,null,null],[5,"blue",null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors k replace hex",
        r#"id,k,n,hex [[1,"red",5,"f00"],[1,"red",5,"e00"],[2,"blue",null,null],[3,"red",7,"f00"],[3,"red",7,"e00"],[4,null,1,null],[5,"blue",9,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors k replace hex as color",
        r#"id,k,n,color [[1,"red",5,"f00"],[1,"red",5,"e00"],[2,"blue",null,null],[3,"red",7,"f00"],[3,"red",7,"e00"],[4,null,1,null],[5,"blue",9,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors k replace hex as k",
        r#"id,n,k [[1,5,"f00"],[1,5,"e00"],[2,null,null],[3,7,"f00"],[3,7,"e00"],[4,1,null],[5,9,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors k append hex as k",
        r#"id,n,k [[1,5,"red"],[1,5,"red"],[2,null,"blue"],[3,7,"red"],[3,7,"red"],[4,1,null],[5,9,"blue"]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors k replace hex, w as weight",
        r#"id,k,n,weight,hex [[1,"red",5,1.5,"f00"],[1,"red",5,null,"e00"],[2,"blue",null,null,null],[3,"red",7,1.5,"f00"],[3,"red",7,null,"e00"],[4,null,1,null,null],[5,"blue",9,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors id",
        r#"id,hex,k,n,w [[1,"f00","red",100,1.5],[2,"e00","red",101,null],[3,"0f0","green",102,2.5],[4,"000",null,1,null],[5,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors id, k",
        r#"id,k,hex,n,w [[1,"red","f00",100,1.5],[2,"blue",null,null,null],[3,"red",null,null,null],[4,null,null,null,null],[5,"blue",null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors id replace k",
        r#"id,n,k [[1,5,"red"],[2,null,"red"],[3,7,"green"],[4,1,null],[5,9,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors id append k",
        r#"id,n,k [[1,5,"red"],[2,null,"blue"],[3,7,"red"],[4,1,null],[5,9,"blue"]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors id append n",
        r#"id,k,n [[1,"red",5],[2,"blue",101],[3,"red",7],[4,null,1],[5,"blue",9]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors id as n",
        r#"id,hex,k,n,w [[1,null,null,null,null],[2,null,null,null,null],[3,null,null,null,null],[4,"f00","red",100,1.5],[5,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors id as n replace hex",
        r#"id,k,n,hex [[1,"red",5,null],[2,"blue",null,null],[3,"red",7,null],[4,null,1,"f00"],[5,"blue",9,null]]"#,
    ),
    (
        "source=rows | fields n, k | lookup colors id as n replace hex",
        r#"n,k,hex [[5,"red",null],[null,"blue",null],[7,"red",null],[1,null,"f00"],[9,"blue",null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors zz",
        "IllegalArgumentException: field [zz] not found; input fields are: [hex, id, k, n, w]",
    ),
    (
        "source=rows | fields id, k, n | lookup colors hex",
        "IllegalArgumentException: field [hex] not found; input fields are: [id, k, n]",
    ),
    (
        "source=rows | fields id, k, n | lookup numbers id replace k",
        "id,n,k [[1,5,7],[2,null,null],[3,7,null],[4,1,null],[5,9,null]]",
    ),
    (
        "source=rows | fields id, k, n | lookup numbers id append z as k",
        r#"id,n,k [[1,5,"red"],[2,null,"blue"],[3,7,"red"],[4,1,null],[5,9,"blue"]]"#,
    ),
    (
        "source=rows | lookup colors k replace hex | fields id, hex, o, p",
        r#"id,hex,o,p [[1,"f00",{"a":1,"c":"x"},1.5],[1,"e00",{"a":1,"c":"x"},1.5],[2,null,{"a":2},2.25],[3,"f00",{"c":"y"},null],[3,"e00",{"c":"y"},null],[4,null,null,4.0],[5,null,{"a":5,"c":"z"},0.5]]"#,
    ),
    (
        "source=rows | fields id, k | lookup colors k | where hex = 'f00'",
        r#"k,hex,id,n,w [["red","f00",1,100,1.5],["red","f00",1,100,1.5]]"#,
    ),
    (
        "source=rows | fields id, k | lookup colors k | stats count() by hex",
        r#"count(),hex [[3,null],[2,"e00"],[2,"f00"]]"#,
    ),
    (
        "source=rows | fields id, k | lookup colors id replace _id",
        r#"id,k,_id [[1,"red","1"],[2,"blue","2"],[3,"red","3"],[4,null,"4"],[5,"blue",null]]"#,
    ),
    (
        "source=rows | fields id, k | lookup colors k as k replace hex",
        r#"id,k,hex [[1,"red","f00"],[1,"red","e00"],[2,"blue",null],[3,"red","f00"],[3,"red","e00"],[4,null,null],[5,"blue",null]]"#,
    ),
    (
        "source=rows | fields id, o.c | lookup second u as o.c replace v",
        r#"id,o.c,v [[1,"x",2],[2,null,null],[3,"y",4],[4,null,null],[5,"z",null]]"#,
    ),
    (
        "source=rows | sort - id | fields id, k | lookup colors id replace w",
        r#"id,k,w [[5,"blue",null],[4,null,null],[3,"red",2.5],[2,"blue",null],[1,"red",1.5]]"#,
    ),
    (
        "source=rows | fields id | lookup colors id replace hex, hex as h2",
        r#"id,h2 [[1,"f00"],[2,"e00"],[3,"0f0"],[4,"000"],[5,null]]"#,
    ),
    (
        "source=rows | fields id, k | lookup colors k, id as id replace n",
        r#"id,k,n [[1,"red",100],[2,"blue",null],[3,"red",null],[4,null,null],[5,"blue",null]]"#,
    ),
    (
        "source=c* | fields k | head 1 | lookup colors k",
        r#"k,hex,id,n,w [["red","f00",1,100,1.5],["red","e00",2,101,null]]"#,
    ),
    (
        "source=rows | lookup colors k | head 2",
        r#"p,b,t,k,o,ts,hex,id,n,w [[1.5,true,"GET /a?x=1 200","red",{"a":1,"c":"x"},"2024-01-01 10:00:00","f00",1,100,1.5],[1.5,true,"GET /a?x=1 200","red",{"a":1,"c":"x"},"2024-01-01 10:00:00","e00",2,101,null]]"#,
    ),
    (
        "source=rows | fields id, k | lookup colors k replace hex as id",
        r#"k,id [["red","f00"],["red","e00"],["blue",null],["red","f00"],["red","e00"],[null,null],["blue",null]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors k append hex, n, w as id",
        r#"k,hex,id,n [["red","f00",1.0,5],["red","e00",1.0,5],["blue",null,2.0,null],["red","f00",3.0,7],["red","e00",3.0,7],[null,null,4.0,1],["blue",null,5.0,9]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors k append n, hex as k",
        r#"id,k,n [[1,"red",5],[1,"red",5],[2,"blue",null],[3,"red",7],[3,"red",7],[4,null,1],[5,"blue",9]]"#,
    ),
    (
        "source=rows | fields id, k, n | lookup colors k append id",
        r#"k,n,id [["red",5,1],["red",5,1],["blue",null,2],["red",7,3],["red",7,3],[null,1,4],["blue",9,5]]"#,
    ),
];

#[test]
fn the_rows_with_columns_of_another_index() {
    check(SHOWN);
}
