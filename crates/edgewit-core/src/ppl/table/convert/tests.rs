use crate::ppl::table::tests::check;

/// Queries and what OpenSearch 3.10 answers.
const CASES: &[(&str, &str)] = &[
    (
        "source=fx | sort id | convert num(k) | fields id, k",
        "id,k [[1,null],[2,null],[3,null]]",
    ),
    (
        "source=fx | sort id | convert auto(id), num(n) as m | fields id, n, m",
        "id,n,m [[1.0,5,5.0],[2.0,null,null],[3.0,-7,-7.0]]",
    ),
    (
        "source=fx | sort id | convert auto(ts) | fields id, ts",
        "id,ts [[1,2024.0],[2,2024.0],[3,null]]",
    ),
    (
        "source=fx | sort id | convert ctime(id) | fields id",
        r#"id [["01/01/1970 00:00:01"],["01/01/1970 00:00:02"],["01/01/1970 00:00:03"]]"#,
    ),
    (
        "source=fx | sort id | convert ctime(n) as c, mktime(k) as m | fields id, c, m",
        r#"id,c,m [[1,"01/01/1970 00:00:05",null],[2,null,null],[3,"12/31/1969 23:59:53",null]]"#,
    ),
    (
        r#"source=fx | sort id | convert timeformat="%Y-%m-%d" ctime(id) as c, mktime(ts) as m | fields id, c, m"#,
        r#"id,c,m [[1,"1970-01-01",null],[2,"1970-01-01",null],[3,"1970-01-01",null]]"#,
    ),
    (
        "source=fx | sort id | convert none(id) as c | fields id, c",
        "id,c [[1,1],[2,2],[3,3]]",
    ),
    (
        "source=fx | sort id | convert none(id) | fields id",
        "id [[1],[2],[3]]",
    ),
    (
        "source=fx | sort id | convert none(id) as id | fields id",
        "id [[1],[2],[3]]",
    ),
    (
        "source=fx | sort id | convert num(id) as n | fields id, n",
        "SemanticCheckException: AS name 'n' conflicts with existing field",
    ),
    (
        "source=fx | sort id | convert num(id) as x, num(n) as x | fields id, x",
        "SemanticCheckException: AS name 'x' is used multiple times in convert",
    ),
    (
        "source=fx | sort id | convert num(id) as x, num(id) as y | fields id, x",
        "SemanticCheckException: Field 'id' cannot be converted more than once",
    ),
    (
        "source=fx | sort id | convert bad(id) | fields id",
        "IllegalArgumentException: Unsupported conversion function 'bad'. Supported functions are: [mstime, ctime, dur2sec, num, memk, auto, none, mktime, rmcomma, rmunit]",
    ),
    (
        "source=fx | sort id | convert NUM(id) as x | fields id, x",
        "id,x [[1,1.0],[2,2.0],[3,3.0]]",
    ),
    (
        "source=fx | sort id | convert num(id) as `a b` | fields id, `a b`",
        "id,a b [[1,1.0],[2,2.0],[3,3.0]]",
    ),
    (
        "source=fx | sort id | convert num(tags) as t, num(ip) as i | fields id, t, i",
        "ExpressionEvaluationException: NUM function expects {[ANY]|[]}, but got [IP]",
    ),
    (
        "source=fx | sort id | convert num(id) as x num(n) as y | fields id, x, y",
        "id,x,y [[1,1.0,5.0],[2,2.0,null],[3,3.0,-7.0]]",
    ),
    (
        "source=fx | sort id | convert num(n)",
        r#"ip,j,id,k,n,tags,ts [["10.1.1.1","{\"a\":{\"b\":1}}",1,"blue",5.0,["x","y"],"2024-01-02 03:04:05"],["192.168.0.1","[1,2]",2,"",null,"z","2024-07-02 13:04:05.123"],[null,null,3,null,-7.0,null,null]]"#,
    ),
    (
        "source=fx | sort id | fields id, n, k | convert num(n) as m, auto(id)",
        r#"id,n,k,m [[1.0,5,"blue",5.0],[2.0,null,"",null],[3.0,-7,null,-7.0]]"#,
    ),
    (
        "source=fx | sort id | fields id | fieldformat x = id * 2",
        "id,x [[1,2],[2,4],[3,6]]",
    ),
    (
        r#"source=fx | sort id | fields id | fieldformat x = "a".tostring(id, "hex")"#,
        r#"id,x [[1,"a1"],[2,"a2"],[3,"a3"]]"#,
    ),
    (
        r#"source=fx | sort id | fields id | fieldformat x = tostring(id, "hex")." b""#,
        r#"id,x [[1,"1 b"],[2,"2 b"],[3,"3 b"]]"#,
    ),
    (
        "source=fx | sort id | fields id | fieldformat x = id + 1, y = x + 1",
        "id,x,y [[1,2,3],[2,3,4],[3,4,5]]",
    ),
    (
        r#"source=fx | sort id | fields id, k | fieldformat k = concat(k, "z")"#,
        r#"id,k [[1,"bluez"],[2,"z"],[3,null]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"10\"\n\"10k\"\n\"1.5m\"\n\"2G\"\n\"3M\"\n\"1K\"\n\"-2m\"\n\"+2m\"\n\"m\"\n\"1e3\"\n\".5m\"\n\"1.5x\"\n\"12kb\"\n\"1.\"\n\"x5\"' | convert memk(v) as n",
        r#"v,n [["10",10.0],["10k",10.0],["1.5m",1536.0],["2G",2097152.0],["3M",3072.0],["1K",1.0],["-2m",-2048.0],["+2m",2048.0],["m",null],["1e3",null],[".5m",null],["1.5x",null],["12kb",null],["1.",1.0],["x5",null]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"01:02:03\"\n\"2+01:02:03\"\n\"1:2:3\"\n\"24:00:00\"\n\"23:59:59\"\n\"00:60:00\"\n\"00:00:60\"\n\"1:2\"\n\"1:2:3:4\"\n\"x+1:2:3\"\n\"+1:2:3\"\n\"90\"\n\"001:2:3\"\n\"a:2:3\"\n\":2:3\"' | convert dur2sec(v) as n",
        r#"v,n [["01:02:03",3723.0],["2+01:02:03",176523.0],["1:2:3",3723.0],["24:00:00",null],["23:59:59",86399.0],["00:60:00",null],["00:00:60",null],["1:2",null],["1:2:3:4",null],["x+1:2:3",null],["+1:2:3",null],["90",90.0],["001:2:3",null],["a:2:3",null],[":2:3",null]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"01:02.500\"\n\"2.5\"\n\"1:2\"\n\"99:59.999\"\n\"100:01\"\n\"01:60\"\n\"1:2.\"\n\"1:2.5\"\n\"1:2.1234\"\n\"a:2\"\n\"1:2.x\"\n\"59.05\"\n\":5\"\n\"45\"' | convert mstime(v) as n",
        r#"v,n [["01:02.500",62.5],["2.5",2.5],["1:2",62.0],["99:59.999",5999.999],["100:01",null],["01:60",null],["1:2.",null],["1:2.5",62.5],["1:2.1234",null],["a:2",null],["1:2.x",null],["59.05",59.05],[":5",null],["45",45.0]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"1,234.5\"\n\"12a\"\n\"1,,2\"\n\"-1,2\"\n\"x\"' | convert rmcomma(v) as n",
        r#"v,n [["1,234.5",1234.5],["12a",null],["1,,2",12.0],["-1,2",-12.0],["x",null]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"12abc\"\n\"-1.5e3kg\"\n\".5x\"\n\"+7m\"\n\"1e\"\n\"2e+3x\"\n\".x\"\n\"abc\"\n\"-x\"\n\"5.\"\n\"1e5\"\n\"3E2m\"\n\"4..5\"\n\"6.7.8\"' | convert rmunit(v) as n",
        r#"v,n [["12abc",12.0],["-1.5e3kg",-1500.0],[".5x",0.5],["+7m",7.0],["1e",1.0],["2e+3x",2000.0],[".x",null],["abc",null],["-x",null],["5.",5.0],["1e5",100000.0],["3E2m",300.0],["4..5",4.0],["6.7.8",6.7]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"1,234.5\"\n\"12abc\"\n\"12 kg\"\n\"x1\"\n\".5\"\n\"-3\"\n\"+3\"\n\"1,2x\"\n\"1٣\"\n\"12.3.4\"\n\"- 3\"\n\"1e2k\"\n\"5%\"' | convert num(v) as n",
        r#"v,n [["1,234.5",1234.5],["12abc",12.0],["12 kg",12.0],["x1",null],[".5",0.5],["-3",-3.0],["+3",3.0],["1,2x",1.0],["1٣",null],["12.3.4",null],["- 3",null],["1e2k",100.0],["5%",5.0]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"1.5m\"\n\"1,234\"\n\"12kg\"\n\"2k\"\n\"2g\"\n\"x\"\n\"1:2:3\"' | convert auto(v) as n",
        r#"v,n [["1.5m",1536.0],["1,234",1234.0],["12kg",12.0],["2k",2.0],["2g",2097152.0],["x",null],["1:2:3",1.0]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"12/31/2023 01:02:03\"\n\"12/31/2023\"\n\"5\"' | convert mktime(v) as n",
        r#"v,n [["12/31/2023 01:02:03",1703984523.0],["12/31/2023",null],["5",5.0]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"2024-01-02 03:04\"' | convert timeformat=\"%Y-%m-%d %H:%M\" mktime(v) as n",
        r#"v,n [["2024-01-02 03:04",1704164640.0]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"2024-01-02\"' | convert timeformat=\"%Y-%m-%d\" mktime(v) as n",
        r#"v,n [["2024-01-02",null]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"24010203\"' | convert timeformat=\"%y%m%d%H\" mktime(v) as n",
        r#"v,n [["24010203",24010203.0]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"2024-01-02 03 PM\"\n\"2024-01-02 03 pm\"' | convert timeformat=\"%Y-%m-%d %I %p\" mktime(v) as n",
        r#"v,n [["2024-01-02 03 PM",1704207600.0],["2024-01-02 03 pm",null]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"2024-01-02 03\"' | convert timeformat=\"%Y-%m-%d %I\" mktime(v) as n",
        r#"v,n [["2024-01-02 03",null]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"2024-02 03\"' | convert timeformat=\"%Y-%d %H\" mktime(v) as n",
        r#"v,n [["2024-02 03",null]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"01-02 03\"' | convert timeformat=\"%m-%d %H\" mktime(v) as n",
        r#"v,n [["01-02 03",null]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"2024-01 03\"' | convert timeformat=\"%Y-%m %H\" mktime(v) as n",
        r#"v,n [["2024-01 03",null]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"2024-01-02 PM\"' | convert timeformat=\"%Y-%m-%d %p\" mktime(v) as n",
        r#"v,n [["2024-01-02 PM",1704218400.0]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"02/01/2024 03:04:05\"' | convert timeformat=\"%d/%m/%Y %H:%M:%S\" mktime(v) as n",
        r#"v,n [["02/01/2024 03:04:05",1704164645.0]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"100%\"' | convert timeformat=\"100%\" mktime(v) as n",
        r#"v,n [["100%",null]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"%q 2024-01-02 03\"' | convert timeformat=\"%q %Y-%m-%d %H\" mktime(v) as n",
        r#"v,n [["%q 2024-01-02 03",null]]"#,
    ),
    (
        r#"source=fx | sort id | fields id, k | fieldformat a = "x". k ." y" | fields id, a"#,
        r#"id,a [[1,"xblue y"],[2,"x y"],[3,null]]"#,
    ),
    (
        r#"source=fx | sort id | fields id, k | fieldformat a = "x".k." y", b = k." z" | fields id, a, b"#,
        r#"id,a,b [[1,"xblue y","blue z"],[2,"x y"," z"],[3,null,null]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"2024-02-30 03\"\n\"2024-04-31 24\"\n\"2024-02-32 03\"\n\"2024-02-28 24\"' | convert timeformat=\"%Y-%m-%d %H\" mktime(v) as n",
        r#"v,n [["2024-02-30 03",1709175600.0],["2024-04-31 24",1714521600.0],["2024-02-32 03",null],["2024-02-28 24",1709164800.0]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"2024-02-30 03:04 PM\"\n\"2024-02-28 13:04 AM\"\n\"2024-02-28 12:04 AM\"' | convert timeformat=\"%Y-%m-%d %I:%M %p\" mktime(v) as n",
        r#"v,n [["2024-02-30 03:04 PM",1709219040.0],["2024-02-28 13:04 AM",null],["2024-02-28 12:04 AM",1709078640.0]]"#,
    ),
    (
        "makeresults format=csv data='v\n\"2024-02-28 03 PM\"\n\"2024-02-28 15 PM\"\n\"2024-02-28 15 AM\"' | convert timeformat=\"%Y-%m-%d %H %p\" mktime(v) as n",
        r#"v,n [["2024-02-28 03 PM",null],["2024-02-28 15 PM",1709132400.0],["2024-02-28 15 AM",null]]"#,
    ),
];

/// Where Edgewit answers otherwise (ADR 0416).
const OWN: &[(&str, &str)] = &[
    (
        "source=fx | sort id | convert num(zz) | fields id",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        r#"source=fx | sort id | fields id | fieldformat x = "a ".id." b""#,
        "ExpressionEvaluationException: CONCAT function expects {[STRING...]}, but got [STRING,INTEGER,STRING]",
    ),
    (
        r#"source=fx | sort id | fields id | fieldformat x = 1 ." a""#,
        "ExpressionEvaluationException: CONCAT function expects {[STRING...]}, but got [INTEGER,STRING]",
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
