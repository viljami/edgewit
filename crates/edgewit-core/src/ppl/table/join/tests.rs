use crate::ppl::table::tests::check;

/// Joins and what they show, as OpenSearch 3.10 answers them, but for the order of the rows (ADR 0409).
const SHOWN: &[(&str, &str)] = &[
    (
        "source=rows | fields id, k | join k colors",
        r#"hex,id,k,n,w [["f00",1,"red",100,1.5],["e00",2,"red",101,null],["f00",1,"red",100,1.5],["e00",2,"red",101,null]]"#,
    ),
    (
        "source=rows | fields id, k | join on k colors",
        r#"id,k,hex,colors.id,colors.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[3,"red","f00",1,"red",100,1.5],[3,"red","e00",2,"red",101,null]]"#,
    ),
    (
        "source=rows | join k [source=colors | fields k, hex] | fields id, k, hex",
        r#"id,k,hex [[1,"red","f00"],[1,"red","e00"],[3,"red","f00"],[3,"red","e00"]]"#,
    ),
    (
        "source=rows | fields id, k, n | join left=l right=r on l.k = r.k colors",
        r#"id,k,n,hex,r.id,r.k,r.n,w [[1,"red",5,"f00",1,"red",100,1.5],[1,"red",5,"e00",2,"red",101,null],[3,"red",7,"f00",1,"red",100,1.5],[3,"red",7,"e00",2,"red",101,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join left=l right=r on l.k = r.k colors | fields id, r.n, n",
        "id,r.n,n [[1,100,5],[1,101,5],[3,100,7],[3,101,7]]",
    ),
    (
        "source=rows | fields id, k, n | join left=l, right=r on l.k = r.k colors",
        r#"id,k,n,hex,r.id,r.k,r.n,w [[1,"red",5,"f00",1,"red",100,1.5],[1,"red",5,"e00",2,"red",101,null],[3,"red",7,"f00",1,"red",100,1.5],[3,"red",7,"e00",2,"red",101,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | left join left=l right=r on l.k = r.k colors",
        r#"id,k,n,hex,r.id,r.k,r.n,w [[1,"red",5,"f00",1,"red",100,1.5],[1,"red",5,"e00",2,"red",101,null],[2,"blue",null,null,null,null,null,null],[3,"red",7,"f00",1,"red",100,1.5],[3,"red",7,"e00",2,"red",101,null],[4,null,1,null,null,null,null,null],[5,"blue",9,null,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | left outer join left=l right=r on l.k = r.k colors",
        r#"id,k,n,hex,r.id,r.k,r.n,w [[1,"red",5,"f00",1,"red",100,1.5],[1,"red",5,"e00",2,"red",101,null],[2,"blue",null,null,null,null,null,null],[3,"red",7,"f00",1,"red",100,1.5],[3,"red",7,"e00",2,"red",101,null],[4,null,1,null,null,null,null,null],[5,"blue",9,null,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | left semi join left=l right=r on l.k = r.k colors",
        r#"id,k,n [[1,"red",5],[3,"red",7]]"#,
    ),
    (
        "source=rows | fields id, k, n | semi join left=l right=r on l.k = r.k colors",
        r#"id,k,n [[1,"red",5],[3,"red",7]]"#,
    ),
    (
        "source=rows | fields id, k, n | left anti join left=l right=r on l.k = r.k colors",
        r#"id,k,n [[2,"blue",null],[5,"blue",9]]"#,
    ),
    (
        "source=rows | fields id, k, n | inner join left=l right=r on l.id = r.id colors",
        r#"id,k,n,hex,r.id,r.k,r.n,w [[1,"red",5,"f00",1,"red",100,1.5],[2,"blue",null,"e00",2,"red",101,null],[3,"red",7,"0f0",3,"green",102,2.5],[4,null,1,"000",4,null,1,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join left=l right=r on l.id < r.id colors",
        r#"id,k,n,hex,r.id,r.k,r.n,w [[1,"red",5,"e00",2,"red",101,null],[1,"red",5,"0f0",3,"green",102,2.5],[1,"red",5,"000",4,null,1,null],[2,"blue",null,"0f0",3,"green",102,2.5],[2,"blue",null,"000",4,null,1,null],[3,"red",7,"000",4,null,1,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join left=l right=r on l.id = r.id and l.k = r.k colors",
        r#"id,k,n,hex,r.id,r.k,r.n,w [[1,"red",5,"f00",1,"red",100,1.5]]"#,
    ),
    (
        "source=rows | fields id, k, n | join on id colors",
        r#"id,k,n,hex,colors.id,colors.k,colors.n,w [[1,"red",5,"f00",1,"red",100,1.5],[2,"blue",null,"e00",2,"red",101,null],[3,"red",7,"0f0",3,"green",102,2.5],[4,null,1,"000",4,null,1,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join id colors",
        r#"hex,id,k,n,w [["f00",1,"red",100,1.5],["e00",2,"red",101,null],["0f0",3,"green",102,2.5],["000",4,null,1,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join overwrite=false id colors",
        r#"id,k,n,hex,w [[1,"red",5,"f00",1.5],[2,"blue",null,"e00",null],[3,"red",7,"0f0",2.5],[4,null,1,"000",null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join overwrite=true id colors",
        r#"hex,id,k,n,w [["f00",1,"red",100,1.5],["e00",2,"red",101,null],["0f0",3,"green",102,2.5],["000",4,null,1,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join type=left id colors",
        r#"hex,id,k,n,w [["f00",1,"red",100,1.5],["e00",2,"red",101,null],["0f0",3,"green",102,2.5],["000",4,null,1,null],[null,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join type=left overwrite=false k colors",
        r#"id,k,n,hex,w [[1,"red",5,"f00",1.5],[1,"red",5,"e00",null],[2,"blue",null,null,null],[3,"red",7,"f00",1.5],[3,"red",7,"e00",null],[4,null,1,null,null],[5,"blue",9,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join type=left max=0 k colors",
        r#"hex,id,k,n,w [["f00",1,"red",100,1.5],["e00",2,"red",101,null],[null,null,null,null,null],["f00",1,"red",100,1.5],["e00",2,"red",101,null],[null,null,null,null,null],[null,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join type=left max=1 k colors",
        r#"hex,id,k,n,w [["f00",1,"red",100,1.5],[null,null,null,null,null],["f00",1,"red",100,1.5],[null,null,null,null,null],[null,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join type=left max=2 overwrite=false k colors",
        r#"id,k,n,hex,w [[1,"red",5,"f00",1.5],[1,"red",5,"e00",null],[2,"blue",null,null,null],[3,"red",7,"f00",1.5],[3,"red",7,"e00",null],[4,null,1,null,null],[5,"blue",9,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join type=outer k colors",
        r#"hex,id,k,n,w [["f00",1,"red",100,1.5],["e00",2,"red",101,null],[null,null,null,null,null],["f00",1,"red",100,1.5],["e00",2,"red",101,null],[null,null,null,null,null],[null,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join type=semi k colors",
        r#"id,k,n [[1,"red",5],[3,"red",7]]"#,
    ),
    (
        "source=rows | fields id, k, n | join type=anti k colors",
        r#"id,k,n [[2,"blue",null],[5,"blue",9]]"#,
    ),
    (
        "source=rows | fields id, k, n | join max=-1 k colors",
        "SemanticCheckException: max option must be a positive integer",
    ),
    (
        "source=rows | fields id, k, n | join id, k colors",
        r#"hex,id,k,n,w [["f00",1,"red",100,1.5]]"#,
    ),
    (
        "source=rows | fields id, k, n | join colors",
        "hex,id,k,n,w []",
    ),
    (
        "source=rows | fields id, k, n | join max=0 [source=colors | fields id, w]",
        r#"k,n,id,w [["red",5,1,1.5],["blue",null,2,null],["red",7,3,2.5],[null,1,4,null]]"#,
    ),
    (
        "source=rows | fields id, k, n | join zz colors",
        "IllegalArgumentException: field [zz] not found; input fields are: [hex, id, k, n, w]",
    ),
    (
        "source=rows | fields id, k, n | join left=l right=r on l.zz = r.k colors",
        "IllegalArgumentException: Field [l.zz] not found.",
    ),
    (
        "source=rows | fields id, k, n | join left=l right=r on l.k = r.zz colors",
        "IllegalArgumentException: Field [r.zz] not found.",
    ),
    (
        "source=rows | fields id, k, n | join left=l right=r on x.k = r.k colors",
        "IllegalArgumentException: Field [x.k] not found.",
    ),
    (
        "source=rows | fields id, k, n | join on k = hex colors",
        "IllegalArgumentException: Ambiguous field: k",
    ),
    (
        "source=rows | fields id, k | join on k = hex colors",
        "IllegalArgumentException: Ambiguous field: k",
    ),
    (
        "source=rows | fields id, k | join on id = w colors",
        "IllegalArgumentException: Ambiguous field: id",
    ),
    (
        "source=rows | fields id, k | left join on rows.k = colors.k colors",
        r#"id,k,hex,colors.id,colors.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[2,"blue",null,null,null,null,null],[3,"red","f00",1,"red",100,1.5],[3,"red","e00",2,"red",101,null],[4,null,null,null,null,null,null],[5,"blue",null,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k | left join on rows.k = c.k colors as c",
        r#"id,k,hex,c.id,c.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[2,"blue",null,null,null,null,null],[3,"red","f00",1,"red",100,1.5],[3,"red","e00",2,"red",101,null],[4,null,null,null,null,null,null],[5,"blue",null,null,null,null,null]]"#,
    ),
    (
        "source=rows as a | fields id, k | join on a.k = b.k [source=colors | where id = 1] as b",
        r#"id,k,hex,b.id,b.k,n,w [[1,"red","f00",1,"red",100,1.5],[3,"red","f00",1,"red",100,1.5]]"#,
    ),
    (
        "source=rows | fields id, k | join left=l right=r where l.k = r.k colors",
        r#"id,k,hex,r.id,r.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[3,"red","f00",1,"red",100,1.5],[3,"red","e00",2,"red",101,null]]"#,
    ),
    (
        "source=rows | fields id, k | join left=l right=r on l.k = r.k [source=colors | fields k, hex | head 1] | stats count() by r.hex",
        r#"count(),r.hex [[2,"f00"]]"#,
    ),
    (
        "source=rows | fields id, k | join left=l right=r on l.k = r.k colors | join left=l right=r on l.id = r.id numbers",
        r#"id,k,hex,r.id,r.k,n,w,z,r.id0,r.k0 [[1,"red","f00",1,"red",100,1.5,"a",1,7],[1,"red","e00",2,"red",101,null,"a",1,7]]"#,
    ),
    (
        "source=rows | fields k | join left=l right=r on l.k = r.k numbers",
        "k,z,id,r.k []",
    ),
    (
        "source=rows | fields id, k | left join left=l right=r on l.k = r.k colors | where isnull(hex)",
        r#"id,k,hex,r.id,r.k,n,w [[2,"blue",null,null,null,null,null],[4,null,null,null,null,null,null],[5,"blue",null,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k | left join left=l right=r on l.k = r.k colors | where r.id = 1 | fields l.k",
        r#"k [["red"],["red"]]"#,
    ),
    (
        "source=rows | fields id, k | left join left=l right=r on l.k = r.k colors | sort - r.n | fields r.n",
        "n [[101],[101],[100],[100],[null],[null],[null]]",
    ),
    (
        "source=rows | fields id, k | join max=0 left=l right=r on l.k = r.k colors",
        r#"id,k,hex,r.id,r.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[3,"red","f00",1,"red",100,1.5],[3,"red","e00",2,"red",101,null]]"#,
    ),
    (
        "source=rows | join max=0 left=l right=r on l.k = r.k colors | fields - ts",
        r#"p,b,t,id,k,n,o,hex,r.id,r.k,r.n,w [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"f00",1,"red",100,1.5],[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"e00",2,"red",101,null],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"f00",1,"red",100,1.5],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"e00",2,"red",101,null]]"#,
    ),
    (
        "source=rows | join type=left k colors | fields id, k, n, hex, p, w, o",
        r#"id,k,n,hex,p,w,o [[1,"red",100,"f00",1.5,1.5,{"a":1,"c":"x"}],[2,"red",101,"e00",1.5,null,{"a":1,"c":"x"}],[null,null,null,null,2.25,null,{"a":2}],[1,"red",100,"f00",null,1.5,{"c":"y"}],[2,"red",101,"e00",null,null,{"c":"y"}],[null,null,null,null,4.0,null,null],[null,null,null,null,0.5,null,{"a":5,"c":"z"}]]"#,
    ),
    (
        "source=rows | fields id, k | join k colors | fields _id, id",
        "IllegalArgumentException: Field [_id] not found.",
    ),
    (
        "source=rows | fields id, k | join k [source=colors | stats max(n) as m by k]",
        r#"id,m,k [[1,101,"red"],[3,101,"red"]]"#,
    ),
    (
        "source=rows | fields id, k | join left=l right=r on l.k = r.k colors | stats sum(l.id), sum(r.id) by l.k",
        r#"sum(l.id),sum(r.id),l.k [[8,6,"red"]]"#,
    ),
    (
        "source=rows | fields id, k | join left=l right=r on l.k = r.k colors | eval z = l.id + r.id, y = r.w | fields z, y",
        "z,y [[2,1.5],[3,null],[4,1.5],[5,null]]",
    ),
    (
        "source=rows | fields id, k | join left=l right=r on l.k = r.k colors | rename r.id as rid | fields rid, l.id",
        "rid,id [[1,1],[2,1],[1,3],[2,3]]",
    ),
    (
        "source=rows | fields id, k | join left=l right=r on l.k = r.k colors | sort - r.id, l.id | fields id, r.id",
        "id,r.id [[1,2],[3,2],[1,1],[3,1]]",
    ),
    (
        "source=rows | fields id, k | join left=l right=r on l.k = r.k colors | dedup r.id | fields r.id",
        "r.id [[1],[2]]",
    ),
    (
        "source=rows | fields id, k | join left=l right=r on l.k = r.k and l.id = 1 colors",
        r#"id,k,hex,r.id,r.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null]]"#,
    ),
    (
        "source=rows | fields id, k | left join left=l right=r on l.k = r.k and l.id = 1 colors",
        r#"id,k,hex,r.id,r.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[2,"blue",null,null,null,null,null],[3,"red",null,null,null,null,null],[4,null,null,null,null,null,null],[5,"blue",null,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k | left join left=l right=r on l.k = r.k and r.id = 1 colors",
        r#"id,k,hex,r.id,r.k,n,w [[1,"red","f00",1,"red",100,1.5],[2,"blue",null,null,null,null,null],[3,"red","f00",1,"red",100,1.5],[4,null,null,null,null,null,null],[5,"blue",null,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k | join left=l right=r on upper(l.k) = upper(r.k) colors",
        r#"id,k,hex,r.id,r.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[3,"red","f00",1,"red",100,1.5],[3,"red","e00",2,"red",101,null]]"#,
    ),
    (
        "source=rows | fields id, k | join left=l right=r on l.k = r.k or l.id = r.id colors",
        r#"id,k,hex,r.id,r.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[2,"blue","e00",2,"red",101,null],[3,"red","f00",1,"red",100,1.5],[3,"red","e00",2,"red",101,null],[3,"red","0f0",3,"green",102,2.5],[4,null,"000",4,null,1,null]]"#,
    ),
    (
        "source=rows | fields id, k | join max=1 left=l right=r on l.k = r.k colors",
        r#"id,k,hex,r.id,r.k,n,w [[1,"red","f00",1,"red",100,1.5],[3,"red","f00",1,"red",100,1.5]]"#,
    ),
    (
        "source=rows | fields id, k | join type=left left=l right=r on l.k = r.k colors",
        r#"id,k,hex,r.id,r.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[2,"blue",null,null,null,null,null],[3,"red","f00",1,"red",100,1.5],[3,"red","e00",2,"red",101,null],[4,null,null,null,null,null,null],[5,"blue",null,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k | join left=l on l.k = colors.k colors",
        r#"id,k,hex,colors.id,colors.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[3,"red","f00",1,"red",100,1.5],[3,"red","e00",2,"red",101,null]]"#,
    ),
    (
        "source=rows | fields id, k | join right=r on rows.k = r.k colors",
        r#"id,k,hex,r.id,r.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[3,"red","f00",1,"red",100,1.5],[3,"red","e00",2,"red",101,null]]"#,
    ),
    (
        "source=rows | fields id, k | join on hex = 'f00' colors",
        r#"id,k,hex,colors.id,colors.k,n,w [[1,"red","f00",1,"red",100,1.5],[2,"blue","f00",1,"red",100,1.5],[3,"red","f00",1,"red",100,1.5],[4,null,"f00",1,"red",100,1.5],[5,"blue","f00",1,"red",100,1.5]]"#,
    ),
    (
        "source=rows | fields id, k | join on k = 'red' colors",
        "IllegalArgumentException: Ambiguous field: k",
    ),
    (
        "source=rows | fields id, k | join k, zz colors",
        "IllegalArgumentException: field [zz] not found; input fields are: [hex, id, k, n, w]",
    ),
    (
        "source=rows | fields id, k | join k hex colors",
        "IllegalArgumentException: field [hex] not found; input fields are: [id, k]",
    ),
    (
        "source=rows | join k colors | fields o.a, k",
        r#"o.a,k [[1,"red"],[1,"red"],[null,"red"],[null,"red"]]"#,
    ),
    (
        "source=rows | fields id, k | join k [source=colors | fields hex]",
        "IllegalArgumentException: field [k] not found; input fields are: [hex]",
    ),
    (
        "source=rows | fields id | join [source=colors | fields hex]",
        r#"id,hex [[1,"f00"],[1,"e00"],[1,"0f0"],[1,"000"],[2,"f00"],[2,"e00"],[2,"0f0"],[2,"000"],[3,"f00"],[3,"e00"],[3,"0f0"],[3,"000"],[4,"f00"],[4,"e00"],[4,"0f0"],[4,"000"],[5,"f00"],[5,"e00"],[5,"0f0"],[5,"000"]]"#,
    ),
    (
        "source=rows | sort id | fields id, k | join k [source=colors | fields k, hex] | reverse",
        r#"id,k,hex [[1,"red","f00"],[1,"red","e00"],[3,"red","f00"],[3,"red","e00"]]"#,
    ),
    (
        "source=rows | join id colors | head 1",
        r#"p,b,t,o,ts,hex,id,k,n,w [[1.5,true,"GET /a?x=1 200",{"a":1,"c":"x"},"2024-01-01 10:00:00","f00",1,"red",100,1.5]]"#,
    ),
    (
        "source=rows | fields id, k | outer join left=l right=r on l.k = r.k colors",
        r#"id,k,hex,r.id,r.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[2,"blue",null,null,null,null,null],[3,"red","f00",1,"red",100,1.5],[3,"red","e00",2,"red",101,null],[4,null,null,null,null,null,null],[5,"blue",null,null,null,null,null]]"#,
    ),
    (
        "source=rows | fields id, k | anti join left=l right=r on l.k = r.k colors",
        r#"id,k [[2,"blue"],[5,"blue"]]"#,
    ),
    (
        "source=rows | fields id, k | join overwrite=false left=l right=r on l.k = r.k colors",
        r#"id,k,hex,r.id,r.k,n,w [[1,"red","f00",1,"red",100,1.5],[1,"red","e00",2,"red",101,null],[3,"red","f00",1,"red",100,1.5],[3,"red","e00",2,"red",101,null]]"#,
    ),
];

#[test]
fn the_rows_that_meet() {
    check(SHOWN);
}
