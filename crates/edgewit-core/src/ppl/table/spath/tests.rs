use super::extracted;
use crate::ppl::table::tests::check;

/// Queries and what OpenSearch 3.10 answers.
const CASES: &[(&str, &str)] = &[
    (
        "source=fx | sort id | spath input=j | fields id, j",
        r#"id,j [[1,{"a.b":"1"}],[2,{"{}":"[1, 2]"}],[3,null]]"#,
    ),
    (
        "source=fx | sort id | spath input=j output=o | fields id, o",
        r#"id,o [[1,{"a.b":"1"}],[2,{"{}":"[1, 2]"}],[3,null]]"#,
    ),
    (
        "source=fx | sort id | spath input=j output=o path=a.b | fields id, o",
        r#"id,o [[1,"1"],[2,null],[3,null]]"#,
    ),
    (
        "source=fx | sort id | spath input=j path=a.b | fields id, `a.b`",
        r#"id,a.b [[1,"1"],[2,null],[3,null]]"#,
    ),
    (
        "source=fx | sort id | spath input=j path=a.b | fields id, a.b",
        r#"id,a.b [[1,"1"],[2,null],[3,null]]"#,
    ),
    (
        "source=fx | sort id | fields id, j | spath input=j path=a.b",
        r#"id,j,a.b [[1,"{\"a\":{\"b\":1}}","1"],[2,"[1,2]",null],[3,null,null]]"#,
    ),
    (
        "source=fx | sort id | fields id, j | spath path=a input=j",
        r#"id,j,a [[1,"{\"a\":{\"b\":1}}","{\"b\":1}"],[2,"[1,2]",null],[3,null,null]]"#,
    ),
    (
        "source=fx | sort id | fields id, j | spath input=j a.b",
        r#"id,j,a.b [[1,"{\"a\":{\"b\":1}}","1"],[2,"[1,2]",null],[3,null,null]]"#,
    ),
    (
        "source=fx | sort id | fields id, j | spath a.b input=j",
        r#"id,j,a.b [[1,"{\"a\":{\"b\":1}}","1"],[2,"[1,2]",null],[3,null,null]]"#,
    ),
    (
        r#"source=fx | sort id | fields id, j | spath input=j path="a.b""#,
        r#"id,j,a.b [[1,"{\"a\":{\"b\":1}}","1"],[2,"[1,2]",null],[3,null,null]]"#,
    ),
    (
        "source=fx | sort id | fields id, j | spath input=j path='a{}.b' output=x",
        r#"id,j,x [[1,"{\"a\":{\"b\":1}}","[]"],[2,"[1,2]",null],[3,null,null]]"#,
    ),
    (
        "source=fx | sort id | fields id, j | spath path=a",
        "IllegalArgumentException: `input` parameter is required for `spath`",
    ),
    (
        "source=fx | sort id | fields id, j | spath",
        "IllegalArgumentException: `input` parameter is required for `spath`",
    ),
    (
        "source=fx | sort id | fields id, j | spath input=zz",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=fx | sort id | fields id, j | spath input=id",
        "ExpressionEvaluationException: JSON_EXTRACT_ALL function expects {[STRING]}, but got [INTEGER]",
    ),
    (
        "source=fx | sort id | fields id, j | spath input=j output=o | eval r = o.a.b | fields r",
        r#"r [["1"],[null],[null]]"#,
    ),
    (
        "source=fx | sort id | fields id, j | spath input=j output=o | eval r = o.`a.b` | fields r",
        r#"r [["1"],[null],[null]]"#,
    ),
    (
        "source=fx | sort id | fields id, j | spath input=j output=o | eval r = typeof(o) | fields r",
        r#"r [["STRUCT"],["STRUCT"],["STRUCT"]]"#,
    ),
    (
        "source=fx | sort id | fields id, j | spath input=j output=o | where o.a.b = 1 | fields id",
        "id [[1]]",
    ),
    (
        "source=fx | sort id | fields id, j | spath input=j | stats count() by j.a.b",
        r#"count(),j.a.b [[2,null],[1,"1"]]"#,
    ),
    (
        r#"source=fx | sort id | head 1 | eval j = '{"a":{"b":1,"c":[1,2,{"d":5}],"e":null,"f":true,"g":1.50},"h":"x","i":[],"k":{},"l":[{"m":1},{"m":2}],"n":[[1,2],[3]]}' | spath input=j | fields j"#,
        r#"j [[{"a.b":"1","a.c{}":"[1, 2]","a.c{}.d":"5","a.e":"null","a.f":"true","a.g":"1.5","h":"x","l{}.m":"[1, 2]","n{}{}":"[1, 2, 3]"}]]"#,
    ),
    (
        r#"source=fx | sort id | head 1 | eval j = '{"a.b":1,"a":{"b":2}}' | spath input=j | fields j"#,
        r#"j [[{"a.b":"[1, 2]"}]]"#,
    ),
    (
        r#"source=fx | sort id | head 1 | eval j = '{"a":1,"a":2}' | spath input=j | fields j"#,
        r#"j [[{"a":"[1, 2]"}]]"#,
    ),
    (
        "source=fx | sort id | head 1 | eval j = '5' | spath input=j | fields j",
        "j [[null]]",
    ),
    (
        r#"source=fx | sort id | head 1 | eval j = '{"a":1' | spath input=j | fields j"#,
        r#"j [[{"a":"1"}]]"#,
    ),
    (
        r#"source=fx | sort id | head 1 | eval j = '[{"a":1},{"a":"x"}]' | spath input=j | fields j"#,
        r#"j [[{"{}.a":"[1, x]"}]]"#,
    ),
    (
        "source=fx | sort id | head 1 | eval j = '{}' | spath input=j | fields j",
        "j [[{}]]",
    ),
    (
        "source=fx | sort id | head 1 | eval j = 'null' | spath input=j | fields j",
        "j [[null]]",
    ),
    (
        r#"source=fx | sort id | eval j = "{\"a\":{\"\":1},\"b\":[1,2]}" | spath input=j output=o | fields id, o.a"#,
        r#"id,o.a [[1,"1"],[2,"1"],[3,"1"]]"#,
    ),
    (
        r#"source=fx | sort id | eval j = "{\"a\":{\"\":1},\"b\":[1,2]}" | spath input=j output=o | eval x = o.a | fields id, x, o.a"#,
        r#"id,x,o.a [[1,"1","1"],[2,"1","1"],[3,"1","1"]]"#,
    ),
    (
        r#"source=fx | sort id | eval j = "{\"a\":1}" | spath input=j output=o | fields id | eval x = o.a"#,
        "IllegalArgumentException: Field [o.a] not found.",
    ),
    (
        r#"source=fx | sort id | eval j = "{\"a\":1}" | eval o.a = 5 | spath input=j output=o | eval x = o.a | fields id, x"#,
        "id,x [[1,5],[2,5],[3,5]]",
    ),
];

/// Where Edgewit answers otherwise (ADR 0416).
const OWN: &[(&str, &str)] = &[(
    r#"source=fx | sort id | head 1 | eval j = '{"a":12345678901,"b":123456789012345678901,"c":1e3,"d":"é"}' | spath input=j | fields j"#,
    r#"j [[{"a":"12345678901","b":"1.2345678901234567E20","c":"1000.0","d":"é"}]]"#,
)];

#[test]
fn the_commands_answer_as_opensearch_does() {
    check(CASES);
}

#[test]
fn some_answers_are_of_edgewit_alone() {
    check(OWN);
}

#[test]
fn a_text_gives_at_most_ten_thousand_paths() {
    let text = |count: usize| {
        let fields: Vec<_> = (0..count).map(|at| format!(r#""a{at}":1"#)).collect();
        format!("{{{}}}", fields.join(","))
    };
    let found =
        [9_999, 10_000, 10_001].map(|count| extracted(&text(count)).map(|found| found.len()));
    assert_eq!(found, [Some(9_999), Some(10_000), Some(10_000)]);
}
