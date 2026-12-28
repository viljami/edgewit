use crate::ppl::table::tests::check;

/// Queries and what OpenSearch 3.10 answers.
const CASES: &[(&str, &str)] = &[
    (
        "source=trav | sort id | graphlookup emp start=air edge=boss-->name as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"name":"Dan","pay":35}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss-->name maxDepth=1 as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Ron","id":2,"name":"Eliot","pay":20}]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"name":"Dan","pay":35},{"id":4,"name":"Andrew","pay":40}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss-->name maxDepth=1 depthField=lvl as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"lvl":0,"name":"Dev","pay":10},{"boss":"Ron","id":2,"lvl":1,"name":"Eliot","pay":20}]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"lvl":0,"name":"Dan","pay":35},{"id":4,"lvl":1,"name":"Andrew","pay":40}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss-->name depthField=lvl as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"lvl":0,"name":"Dev","pay":10}]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"lvl":0,"name":"Dan","pay":35}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss<->name as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"name":"Dan","pay":35}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss<->name maxDepth=1 as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Ron","id":2,"name":"Eliot","pay":20}]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"name":"Dan","pay":35},{"boss":"Andrew","friends":"Dev","id":3,"name":"Ron","pay":30},{"id":4,"name":"Andrew","pay":40}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=friends-->name as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"name":"Dan","pay":35}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=friends-->name supportArray=true as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"name":"Dan","pay":35}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=many edge=boss-->name supportArray=true as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Ron","friends":["Dan"],"id":5,"name":"Asya","pay":25}]],["Dan",2,null,"y",[]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=many edge=boss-->name as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Ron","friends":["Dan"],"id":5,"name":"Asya","pay":25}]],["Dan",2,null,"y",[]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss-->name filter=(pay > 20) as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"name":"Dan","pay":35}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss-->name batchMode=true as r",
        r#"air,r [[[{"air":"Dev","id":1,"many":["Dev","Asya"],"who":"x"},{"air":"Dan","id":2,"who":"y"},{"id":3,"who":"z"}],[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Andrew","id":6,"name":"Dan","pay":35}]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss-->name batchMode=true usePIT=true depthField=d as r",
        r#"air,r [[[{"air":"Dev","id":1,"many":["Dev","Asya"],"who":"x"},{"air":"Dan","id":2,"who":"y"},{"id":3,"who":"z"}],[{"boss":"Eliot","d":0,"friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Andrew","d":0,"id":6,"name":"Dan","pay":35}]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss-->name usePIT=true as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"name":"Dan","pay":35}]],[null,3,null,"z",[]]]"#,
    ),
    (
        r#"graphlookup emp start="Dev" edge=boss-->name as r"#,
        r#"r [[[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]]]"#,
    ),
    (
        r#"graphlookup emp start="nobody" edge=boss-->name as r"#,
        "r [[[]]]",
    ),
    (
        "source=trav | graphLookup emp start=zz edge=boss-->name as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[]],["Dan",2,null,"y",[]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss-->name as id",
        r#"air,id,many,who,id0 [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"name":"Dan","pay":35}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=id edge=id-->pay as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[]],["Dan",2,null,"y",[]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss-->name maxDepth=-1 as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"name":"Dan","pay":35}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss-->name depthField=name as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":0,"pay":10}]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"name":0,"pay":35}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss<->name filter=(pay > 20) depthField=x as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[]],["Dan",2,null,"y",[{"boss":"Andrew","id":6,"name":"Dan","pay":35,"x":0}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=name-->boss as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[]],["Dan",2,null,"y",[]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | head 1 | graphLookup emp start=air edge=boss-->name as r | fields who, r",
        r#"who,r [["x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]]]"#,
    ),
    (
        "source=trav | sort id | graphlookup emp start=air edge=boss-->name maxDepth=5 depthField=d as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","d":0,"friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Ron","d":1,"id":2,"name":"Eliot","pay":20},{"boss":"Andrew","d":2,"friends":"Dev","id":3,"name":"Ron","pay":30},{"d":3,"id":4,"name":"Andrew","pay":40}]],["Dan",2,null,"y",[{"boss":"Andrew","d":0,"id":6,"name":"Dan","pay":35},{"d":1,"id":4,"name":"Andrew","pay":40}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphlookup emp start=air edge=boss<->name maxDepth=5 depthField=d as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","d":0,"friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Ron","d":1,"id":2,"name":"Eliot","pay":20},{"boss":"Andrew","d":2,"friends":"Dev","id":3,"name":"Ron","pay":30},{"boss":"Ron","d":2,"friends":["Dan"],"id":5,"name":"Asya","pay":25},{"d":3,"id":4,"name":"Andrew","pay":40},{"boss":"Andrew","d":3,"id":6,"name":"Dan","pay":35}]],["Dan",2,null,"y",[{"boss":"Andrew","d":0,"id":6,"name":"Dan","pay":35},{"boss":"Andrew","d":1,"friends":"Dev","id":3,"name":"Ron","pay":30},{"d":1,"id":4,"name":"Andrew","pay":40},{"boss":"Ron","d":2,"id":2,"name":"Eliot","pay":20},{"boss":"Ron","d":2,"friends":["Dan"],"id":5,"name":"Asya","pay":25},{"boss":"Eliot","d":3,"friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphlookup emp start=air edge=friends<->name maxDepth=2 depthField=d as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","d":0,"friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Andrew","d":0,"friends":"Dev","id":3,"name":"Ron","pay":30},{"boss":"Ron","d":1,"friends":["Dan"],"id":5,"name":"Asya","pay":25},{"boss":"Andrew","d":2,"id":6,"name":"Dan","pay":35}]],["Dan",2,null,"y",[{"boss":"Ron","d":0,"friends":["Dan"],"id":5,"name":"Asya","pay":25},{"boss":"Andrew","d":0,"id":6,"name":"Dan","pay":35},{"boss":"Eliot","d":1,"friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Andrew","d":2,"friends":"Dev","id":3,"name":"Ron","pay":30}]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphlookup emp start=many edge=boss-->name maxDepth=1 batchMode=true depthField=d as r",
        r#"many,r [[[{"air":"Dev","id":1,"many":["Dev","Asya"],"who":"x"},{"air":"Dan","id":2,"who":"y"},{"id":3,"who":"z"}],[{"boss":"Eliot","d":0,"friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Ron","d":0,"friends":["Dan"],"id":5,"name":"Asya","pay":25},{"boss":"Ron","d":1,"id":2,"name":"Eliot","pay":20},{"boss":"Andrew","d":1,"friends":"Dev","id":3,"name":"Ron","pay":30}]]]"#,
    ),
    (
        "source=trav | sort id | graphlookup emp start=many edge=friends-->boss maxDepth=3 as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[]],["Dan",2,null,"y",[]],[null,3,null,"z",[]]]"#,
    ),
    (
        "source=trav | sort id | graphlookup emp start=id edge=id-->id maxDepth=3 as r",
        r#"air,id,many,who,r [["Dev",1,["Dev","Asya"],"x",[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]],["Dan",2,null,"y",[{"boss":"Ron","id":2,"name":"Eliot","pay":20}]],[null,3,null,"z",[{"boss":"Andrew","friends":"Dev","id":3,"name":"Ron","pay":30}]]]"#,
    ),
    (
        "source=trav | sort id | graphlookup emp start=id edge=pay-->id as r | fields id, r",
        r#"id,r [[1,[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]],[2,[{"boss":"Ron","id":2,"name":"Eliot","pay":20}]],[3,[{"boss":"Andrew","friends":"Dev","id":3,"name":"Ron","pay":30}]]]"#,
    ),
    (
        "source=trav | sort id | graphlookup emp start=air edge=boss-->name as r | where id = 1 | fields r",
        r#"r [[[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]]]"#,
    ),
    (
        "source=trav | sort id | graphlookup emp start=air edge=boss-->name as r | eval n = array_length(r) | fields id, n",
        "id,n [[1,1],[2,1],[3,0]]",
    ),
    (
        "source=trav | sort id | graphlookup emp start=zz edge=boss-->name batchMode=true as r",
        r#"zz,r [[[{"air":"Dev","id":1,"many":["Dev","Asya"],"who":"x"},{"air":"Dan","id":2,"who":"y"},{"id":3,"who":"z"}],[]]]"#,
    ),
    (
        "source=trav | where id > 5 | graphlookup emp start=air edge=boss-->name as r",
        "air,id,many,who,r []",
    ),
    (
        "source=trav | where id > 5 | graphlookup emp start=air edge=boss-->name batchMode=true as r",
        "air,r [[[],[]]]",
    ),
    (
        "source=trav | sort id | fields who | graphlookup emp start=air edge=boss-->name as r",
        r#"who,r [["x",[]],["y",[]],["z",[]]]"#,
    ),
    (
        r#"graphlookup emp start="Dev" edge=boss-->name maxDepth=9 depthField=d as r"#,
        r#"r [[[{"boss":"Eliot","d":0,"friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Ron","d":1,"id":2,"name":"Eliot","pay":20},{"boss":"Andrew","d":2,"friends":"Dev","id":3,"name":"Ron","pay":30},{"d":3,"id":4,"name":"Andrew","pay":40}]]]"#,
    ),
    (
        r#"graphlookup emp start="Dev" edge=boss-->name maxDepth=9 filter=(pay < 40) as r"#,
        r#"r [[[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Ron","id":2,"name":"Eliot","pay":20},{"boss":"Andrew","friends":"Dev","id":3,"name":"Ron","pay":30}]]]"#,
    ),
    (
        "graphlookup emp start=1 edge=id-->id as r",
        r#"r [[[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]]]"#,
    ),
    (
        r#"graphlookup emp start="1" edge=pay-->id as r | fields r"#,
        r#"r [[[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]]]"#,
    ),
    (
        r#"graphlookup emp start="Dev" edge=boss-->name as r | eval a = 1"#,
        r#"r,a [[[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}],1]]"#,
    ),
    (
        r#"graphlookup emp start="Dev" edge=boss-->name batchMode=true as r"#,
        r#"r [[[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}]]]"#,
    ),
    (
        "source=trav | sort id | graphlookup emp start=air edge=boss-->name filter=(zz > 1) as r",
        "IllegalArgumentException: Field [zz] not found.",
    ),
];

/// Where Edgewit answers otherwise (ADR 0417).
const OWN: &[(&str, &str)] = &[
    (
        r#"graphlookup emp start="Dev" edge=boss-->name maxDepth=1 as r | expand r | fields r.name"#,
        r#"r.name [["Dev"],["Eliot"]]"#,
    ),
    (
        "source=trav | graphLookup emp start=air edge=zz-->name as r",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=trav | graphLookup emp start=air edge=boss-->zz as r",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=trav | sort id | graphlookup emp start=air edge=boss-->name as r | expand r | fields id, r",
        r#"id,r [[1,{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10}],[2,{"boss":"Andrew","id":6,"name":"Dan","pay":35}]]"#,
    ),
    (
        "source=trav | sort id | graphlookup emp start=air edge=boss-->name batchMode=true as air",
        r#"air,air0 [[[{"air":"Dev","id":1,"many":["Dev","Asya"],"who":"x"},{"air":"Dan","id":2,"who":"y"},{"id":3,"who":"z"}],[{"boss":"Eliot","friends":["Ron","Asya"],"id":1,"name":"Dev","pay":10},{"boss":"Andrew","id":6,"name":"Dan","pay":35}]]]"#,
    ),
    (
        "graphlookup emp start=name edge=boss-->name as r",
        "SyntaxCheckException: [name] is not a valid term at this part of the query: 'graphlookup emp start=name' <-- HERE.",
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
