use crate::ppl::table::tests::check;

/// Queries and what OpenSearch 3.10 answers.
const CASES: &[(&str, &str)] = &[
    (
        "source=fx | sort id | fields id, n | foreach id n [eval <<FIELD>> = <<FIELD>> * 10]",
        "id,n [[10,50],[20,null],[30,-70]]",
    ),
    (
        "source=fx | sort id | fields id, n | foreach * [eval <<FIELD>>_x = <<FIELD>> + 1]",
        "id,n,id_x,n_x [[1,5,2,6],[2,null,3,null],[3,-7,4,-6]]",
    ),
    (
        "source=fx | sort id | fields id, n | foreach * [eval x_<<MATCHSTR>> = <<FIELD>> + 1]",
        "id,n,x_id,x_n [[1,5,2,6],[2,null,3,null],[3,-7,4,-6]]",
    ),
    (
        "source=fx | sort id | fields id, n | eval a_1 = 1, a_2 = 2 | foreach a_* [eval b_<<MATCHSTR>> = <<FIELD>> * 2]",
        "id,n,a_1,a_2,b_1,b_2 [[1,5,1,2,2,4],[2,null,1,2,2,4],[3,-7,1,2,2,4]]",
    ),
    (
        "source=fx | sort id | fields id | eval a_1_x = 1, a_2_y = 2 | foreach a_*_* [eval <<MATCHSEG2>><<MATCHSEG1>> = <<FIELD>> * 2]",
        "id,a_1_x,a_2_y,x1,y2 [[1,1,2,2,4],[2,1,2,2,4],[3,1,2,2,4]]",
    ),
    (
        "source=fx | sort id | fields id, n | eval t = 0 | foreach id n [eval t = t + <<FIELD>>]",
        "id,n,t [[1,5,6],[2,null,null],[3,-7,-4]]",
    ),
    (
        "source=fx | sort id | fields id, n | eval t = 0 | foreach mode=multifield id n [eval t = t + <<FIELD>>]",
        "id,n,t [[1,5,6],[2,null,null],[3,-7,-4]]",
    ),
    (
        "source=fx | sort id | fields id, n | foreach zz [eval <<FIELD>> = 1]",
        "id,n [[1,5],[2,null],[3,-7]]",
    ),
    (
        "source=fx | sort id | fields id, n | foreach id [eval x = '<<FIELD>>']",
        r#"id,n,x [[1,5,"id"],[2,null,"id"],[3,-7,"id"]]"#,
    ),
    (
        r#"source=fx | sort id | fields id, n | foreach id [eval x = "<<FIELD>>"]"#,
        r#"id,n,x [[1,5,"id"],[2,null,"id"],[3,-7,"id"]]"#,
    ),
    (
        r#"source=fx | sort id | fields id, n | foreach i* [eval x = "<<MATCHSTR>>"]"#,
        r#"id,n,x [[1,5,"d"],[2,null,"d"],[3,-7,"d"]]"#,
    ),
    (
        "source=fx | sort id | fields id, n | foreach i* [eval x = <<MATCHSTR>>]",
        r#"id,n,x [[1,5,"d"],[2,null,"d"],[3,-7,"d"]]"#,
    ),
    (
        "source=fx | sort id | fields id, n | foreach fieldstr=f id n [eval f = f + 1]",
        "id,n,f [[1,5,6],[2,null,null],[3,-7,-6]]",
    ),
    (
        "source=fx | sort id | fields id, n | foreach fieldstr=F id n [eval <<F>> = <<F>> + 1]",
        "id,n [[2,6],[3,null],[4,-6]]",
    ),
    (
        "source=fx | sort id | fields id, n | foreach matchstr=m i* [eval <<m>>q = <<FIELD>> + 1]",
        "id,n,dq [[1,5,2],[2,null,3],[3,-7,4]]",
    ),
    (
        "source=fx | sort id | fields id, n | foreach id n [eval a = <<FIELD>>, b = a + 1]",
        "id,n,a,b [[1,5,5,6],[2,null,null,null],[3,-7,-7,-6]]",
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=multivalue l [eval t = t + <<ITEM>>]",
        "id,l,t [[1,[1,2,3],6],[2,[1,2,3],6],[3,[1,2,3],6]]",
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=multivalue l [eval t = t + <<ITEM>> * id]",
        "id,l,t [[1,[1,2,3],6],[2,[1,2,3],12],[3,[1,2,3],18]]",
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=multivalue l [eval t = t + <<ITER>>]",
        "id,l,t [[1,[1,2,3],3],[2,[1,2,3],3],[3,[1,2,3],3]]",
    ),
    (
        "source=fx | sort id | fields id | eval l = array('a', 'b'), t = '' | foreach mode=multivalue l [eval t = concat(t, <<ITEM>>)]",
        r#"id,l,t [[1,["a","b"],"ab"],[2,["a","b"],"ab"],[3,["a","b"],"ab"]]"#,
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach l [eval t = t + <<ITEM>>]",
        "SemanticCheckException: Unresolved foreach placeholder <<ITEM>>",
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=multivalue itemstr=v l [eval t = t + v]",
        "id,l,t [[1,[1,2,3],6],[2,[1,2,3],6],[3,[1,2,3],6]]",
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0, u = 1 | foreach mode=multivalue l [eval t = t + <<ITEM>>, u = u * <<ITEM>>]",
        "id,l,t,u [[1,[1,2,3],6,6],[2,[1,2,3],6,6],[3,[1,2,3],6,6]]",
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0, u = 1 | foreach mode=multivalue l [eval t = t + <<ITEM>>, u = t]",
        "id,l,t,u [[1,[1,2,3],6,6],[2,[1,2,3],6,6],[3,[1,2,3],6,6]]",
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1, 2, 3) | foreach mode=multivalue l [eval t = <<ITEM>>]",
        "IllegalArgumentException: Field [t] not found.",
    ),
    (
        "source=fx | sort id | fields id | eval t = 0 | foreach mode=multivalue id [eval t = t + <<ITEM>>]",
        "id,t [[1,0],[2,0],[3,0]]",
    ),
    (
        r#"source=fx | sort id | fields id | eval t = 0 | foreach mode=json_array "[1,2,3]" [eval t = t + <<ITEM>>]"#,
        "id,t [[1,6.0],[2,6.0],[3,6.0]]",
    ),
    (
        "source=fx | sort id | fields id | eval t = 0 | foreach mode=json_array json_array(1,2,3) [eval t = t + <<ITEM>>]",
        "id,t [[1,6.0],[2,6.0],[3,6.0]]",
    ),
    (
        "source=fx | sort id | fields id | eval t = 0 | foreach mode=json_array json_array(1,'a') [eval t = t + <<ITEM>>]",
        "SemanticCheckException: foreach json_array elements must be consistently strings or numbers",
    ),
    (
        "source=fx | sort id | fields id, j | eval t = 0 | foreach mode=json_array j [eval t = t + <<ITEM>>]",
        r#"id,j,t [[1,"{\"a\":{\"b\":1}}",0.0],[2,"[1,2]",3.0],[3,null,null]]"#,
    ),
    (
        "source=fx | sort id | fields id, j | eval t = '' | foreach mode=json_array j [eval t = concat(t, <<ITEM>>)]",
        r#"id,j,t [[1,"{\"a\":{\"b\":1}}",""],[2,"[1,2]","12"],[3,null,null]]"#,
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=auto_collections l [eval t = t + <<ITEM>>]",
        "id,l,t [[1,[1,2,3],6],[2,[1,2,3],6],[3,[1,2,3],6]]",
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=auto_collections [eval t = t + <<ITEM>>]",
        "id,l,t [[1,[1,2,3],6],[2,[1,2,3],6],[3,[1,2,3],6]]",
    ),
    (
        "source=fx | sort id | fields id | eval t = 0 | foreach mode=auto_collections [eval t = t + <<ITEM>>]",
        "SemanticCheckException: foreach auto_collections mode requires a multivalue field or JSON array",
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1), m = array(2), t = 0 | foreach mode=multivalue l m [eval t = t + <<ITEM>>]",
        "IllegalArgumentException: foreach collection modes accept exactly one field",
    ),
    (
        "source=fx | sort id | fields id | foreach mode=bad id [eval t = 1]",
        "IllegalArgumentException: foreach mode [bad] is not supported",
    ),
    (
        "source=fx | sort id | fields id | foreach [eval t = 1]",
        "id [[1],[2],[3]]",
    ),
    (
        "source=fx | sort id | fields id | foreach id [eval <<ZZ>> = 1]",
        "id,<<ZZ>> [[1,1],[2,1],[3,1]]",
    ),
    (
        "source=fx | sort id | fields id | foreach id [eval a = <<ZZ>>]",
        "SemanticCheckException: Unresolved foreach placeholder <<ZZ>>",
    ),
    (
        "source=fx | sort id | fields id, n, k | foreach n k [eval <<FIELD>>_null = isnull(<<FIELD>>)]",
        r#"id,n,k,n_null,k_null [[1,5,"blue",false,false],[2,null,"",true,false],[3,-7,null,false,true]]"#,
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1, null, 3), t = 0 | foreach mode=multivalue l [eval t = t + <<ITEM>>]",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (
        "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=multivalue l [eval t = if(<<ITEM>> > 1, t + 1, t)]",
        "id,l,t [[1,[1,2,3],2],[2,[1,2,3],2],[3,[1,2,3],2]]",
    ),
    (
        r#"source=fx | sort id | fields id | eval t = 0 | foreach mode=json_array "[1,\"a\"]" [eval t = t + <<ITEM>>]"#,
        "SemanticCheckException: foreach json_array elements must be consistently strings or numbers",
    ),
    (
        "source=fx | sort id | foreach mode=json_array json_array(1,2) [eval t = concat(t, <<ITEM>>)] | fields id",
        "IllegalArgumentException: Field [t] not found.",
    ),
    (
        r#"source=fx | sort id | eval t = 0, j = "[1,2]" | foreach mode=json_array j [eval t = t + <<ITEM>>] | fields id, t"#,
        "id,t [[1,3.0],[2,3.0],[3,3.0]]",
    ),
    (
        r#"source=fx | sort id | eval t = "", j = "[1,2]" | foreach mode=json_array j [eval t = concat(t, <<ITEM>>)] | fields id, t"#,
        r#"id,t [[1,"12"],[2,"12"],[3,"12"]]"#,
    ),
    (
        r#"source=fx | sort id | eval t = 0, j = "[1,2]" | foreach mode=json_array j [eval t = if(<<ITEM>> > 1, t + 1, t)] | fields id, t"#,
        "id,t [[1,1],[2,1],[3,1]]",
    ),
    (
        r#"source=fx | sort id | eval t = 0, j = "[1,2]" | foreach mode=json_array j [eval t = if(1 < <<ITEM>>, t + 1, t)] | fields id, t"#,
        "id,t [[1,1],[2,1],[3,1]]",
    ),
    (
        r#"source=fx | sort id | eval t = 0, j = "[1,2]" | foreach mode=json_array j [eval t = if(<<ITEM>> = "2", t + 1, t)] | fields id, t"#,
        "id,t [[1,1],[2,1],[3,1]]",
    ),
    (
        r#"source=fx | sort id | eval t = 0, j = "[1,2]" | foreach mode=json_array j [eval t = if(<<ITEM>> > 1 and t < 5, t + 1, t)] | fields id, t"#,
        "id,t [[1,1],[2,1],[3,1]]",
    ),
    (
        r#"source=fx | sort id | eval t = 0, j = "[1,2]" | foreach mode=json_array j [eval t = case(<<ITEM>> > 1, 7 else t)] | fields id, t"#,
        "id,t [[1,7],[2,7],[3,7]]",
    ),
    (
        r#"source=fx | sort id | eval t = 0, j = "[1,2]" | foreach mode=json_array j [eval t = abs(<<ITEM>> * 2)] | fields id, t"#,
        "id,t [[1,4.0],[2,4.0],[3,4.0]]",
    ),
    (
        r#"source=fx | sort id | eval t = "" | foreach mode=json_array "[null,1]" [eval t = concat(t, "x")] | fields id, t"#,
        r#"id,t [[1,"xx"],[2,"xx"],[3,"xx"]]"#,
    ),
    (
        r#"source=fx | sort id | eval t = 0 | foreach mode=json_array "[null,1]" [eval t = t + <<ITEM>>] | fields id, t"#,
        "id,t [[1,null],[2,null],[3,null]]",
    ),
    (
        r#"source=fx | sort id | eval t = "" | foreach mode=json_array lower("[1]") [eval t = concat(t, <<ITEM>>)] | fields id, t"#,
        r#"id,t [[1,"1"],[2,"1"],[3,"1"]]"#,
    ),
    (
        r#"source=fx | sort id | eval t = "" | foreach json_array("a","b") [eval t = concat(t, <<ITEM>>)] | fields id, t"#,
        r#"id,t [[1,"ab"],[2,"ab"],[3,"ab"]]"#,
    ),
    (
        "source=fx | sort id | eval t = 1, json_array = 5 | foreach json_array [eval <<FIELD>> = 6] | fields id, json_array",
        "id,json_array [[1,6],[2,6],[3,6]]",
    ),
    (
        r#"source=fx | sort id | eval a = 0, b = "", j = "[1,2]" | foreach mode=json_array j [eval a = a + <<ITEM>>, b = concat(b, "x")] | eval x = typeof(a), y = typeof(b) | fields a, b, x, y"#,
        r#"a,b,x,y [[3.0,"xx","DOUBLE","STRING"],[3.0,"xx","DOUBLE","STRING"],[3.0,"xx","DOUBLE","STRING"]]"#,
    ),
    (
        "source=fx | sort id | foreach mode=multivalue l l [eval t = 1]",
        "IllegalArgumentException: foreach collection modes accept exactly one field",
    ),
];

/// Where Edgewit answers otherwise (ADR 0416).
const OWN: &[(&str, &str)] = &[
    (
        r#"source=fx | sort id | fields id | foreach "id" [eval x = 1]"#,
        "id,x [[1,1],[2,1],[3,1]]",
    ),
    (
        r#"source=fx | sort id | head 1 | eval t = 0, j = "[1,2]" | foreach mode=json_array j [eval t = abs(-<<ITEM>>)] | fields id, t"#,
        "id,t [[1,2.0]]",
    ),
    (
        "source=fx | sort id | head 1 | convert ctime(id) as c, num(n) as d | eval x = typeof(c), y = typeof(d) | fields x, y",
        r#"x,y [["STRING","DOUBLE"]]"#,
    ),
];

#[test]
fn the_commands_answer_as_opensearch_does() {
    check(CASES);
}

#[test]
fn some_answers_are_of_edgewit_alone() {
    check(OWN);
}
