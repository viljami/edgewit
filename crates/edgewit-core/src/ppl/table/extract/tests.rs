use crate::ppl::table::tests::check;

/// Commands on the five rows and what they show, as OpenSearch 3.10 answers them (ADR 0408 has the exceptions).
const SHOWN: &[(&str, &str)] = &[
    ("regex k = 're.*' | fields id", "id [[1],[3]]"),
    ("regex k != 'red' | fields id", "id [[2],[5]]"),
    ("regex t='GET' | fields id", "id [[1],[3]]"),
    (
        "regex n='5' | fields id",
        "IllegalArgumentException: Regex command requires field of string type, but got BIGINT for field 'n'",
    ),
    (
        "regex zz='a' | fields id",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (r#"regex k="r.d" | fields id"#, "id [[1],[3]]"),
    ("regex k='(?i)RED' | fields id", "id [[1],[3]]"),
    (
        r"parse t '(?<verb>\w+) (?<path>\S+)' | fields id, verb, path",
        r#"id,verb,path [[1,"",""],[2,"",""],[3,"",""],[4,"nothing","here"],[5,"",""]]"#,
    ),
    (
        "parse t '(?<verb>[A-Z]+) .*' | fields verb",
        r#"verb [["GET"],["POST"],["GET"],[""],[""]]"#,
    ),
    (
        "parse t '(?<verb>[A-Z]+)' | fields verb",
        r#"verb [[""],[""],[""],[""],[""]]"#,
    ),
    (
        "parse t '(?<k>[A-Z]+) .*' | fields id, k",
        r#"id,k [[1,"GET"],[2,"POST"],[3,"GET"],[4,""],[5,""]]"#,
    ),
    (
        "parse t '(?<k>[A-Z]+) .*'",
        r#"p,b,t,id,n,o,ts,k [[1.5,true,"GET /a?x=1 200",1,5,{"a":1,"c":"x"},"2024-01-01 10:00:00","GET"],[2.25,false,"POST /b 404",2,null,{"a":2},"2024-01-02 10:00:00","POST"],[null,null,"GET /c 500",3,7,{"c":"y"},"2024-01-03 10:00:00","GET"],[4.0,true,"nothing here",4,1,null,"2024-01-04 10:00:00",""],[0.5,false,null,5,9,{"a":5,"c":"z"},"2024-01-05 10:00:00",""]]"#,
    ),
    (
        "parse t '.*'",
        r#"p,b,t,id,k,n,o,ts [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "parse t '('",
        r#"p,b,t,id,k,n,o,ts [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "parse n '(?<x>.)' | fields x",
        "ExpressionEvaluationException: INTERNAL_PARSE function expects {[STRING,STRING,STRING]}, but got [LONG,STRING,STRING]",
    ),
    (
        "parse upper(t) '(?<x>.).*' | fields x",
        r#"x [["G"],["P"],["G"],["N"],[""]]"#,
    ),
    (
        "parse zz '(?<x>.).*' | fields x",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "parse t '(?<a_b>.).*' | fields a_b",
        "IllegalArgumentException: Invalid capture group name 'a_b'.",
    ),
    (
        r#"parse t "(?<num>\d+).*" | where num > 1"#,
        "p,b,t,id,k,n,o,ts,num []",
    ),
    (
        r"parse t '.* (?<num>\d+)$' | where cast(num as int) > 300 | fields id, num",
        r#"id,num [[2,"404"],[3,"500"]]"#,
    ),
    (
        r"parse t '.* (?<num>\d+)$' | where num > 300 | fields id, num",
        r#"id,num [[2,"404"],[3,"500"]]"#,
    ),
    (
        r"parse t '.* (?<num>\d+)$' | stats count() by num",
        r#"count(),num [[2,""],[1,"200"],[1,"404"],[1,"500"]]"#,
    ),
    (
        "grok t '%{WORD:verb} %{NOTSPACE:path}' | fields id, verb, path",
        r#"id,verb,path [[1,"GET","/a?x=1"],[2,"POST","/b"],[3,"GET","/c"],[4,"nothing","here"],[5,"",""]]"#,
    ),
    (
        "grok t '%{WORD:verb} %{NOTSPACE:path} %{INT:code:int}' | fields id, verb, code",
        "IllegalArgumentException: Field [code] not found.",
    ),
    (
        "grok t '%{WORD} %{NOTSPACE:path}' | fields id, path",
        r#"id,path [[1,"/a?x=1"],[2,"/b"],[3,"/c"],[4,"here"],[5,""]]"#,
    ),
    (
        "grok t '%{WORD} %{NOTSPACE:path}'",
        r#"p,b,t,id,k,n,o,ts,WORD,path [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00","GET","/a?x=1"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00","POST","/b"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00","GET","/c"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00","nothing","here"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00","",""]]"#,
    ),
    (
        "grok t '%{NOPE:verb}' | fields verb",
        "IllegalArgumentException: No definition for key 'NOPE' found, aborting",
    ),
    ("grok t 'x' | fields id", "id [[1],[2],[3],[4],[5]]"),
    (
        r"grok t '(?<first>\w)' | fields id, first",
        "IllegalArgumentException: Field [first] not found.",
    ),
    (
        "grok n '%{WORD:w}' | fields w",
        "ExpressionEvaluationException: INTERNAL_GROK function expects {[STRING,STRING,STRING]}, but got [LONG,STRING,STRING]",
    ),
    (
        "rex field=t '(?<verb>[A-Z]+)' | fields id, verb",
        r#"id,verb [[1,"GET"],[2,"POST"],[3,"GET"],[4,null],[5,null]]"#,
    ),
    (
        "rex field=t '(?<ch>[A-Z])' max_match=2 | fields id, ch",
        r#"id,ch [[1,["G","E"]],[2,["P","O"]],[3,["G","E"]],[4,null],[5,null]]"#,
    ),
    (
        "rex field=t '(?<ch>[A-Z])' max_match=0 | fields id, ch",
        r#"id,ch [[1,["G","E","T"]],[2,["P","O","S","T"]],[3,["G","E","T"]],[4,null],[5,null]]"#,
    ),
    (
        "rex field=t max_match=2 '(?<ch>[A-Z])' | fields id, ch",
        r#"id,ch [[1,["G","E"]],[2,["P","O"]],[3,["G","E"]],[4,null],[5,null]]"#,
    ),
    (
        "rex field=t '(?<ch>[A-Z])' max_match=1 | fields id, ch",
        r#"id,ch [[1,"G"],[2,"P"],[3,"G"],[4,null],[5,null]]"#,
    ),
    (
        "rex field=t '(?<ch>[A-Z])(?<d>.)' offset_field=off | fields id, ch, off",
        r#"id,ch,off [[1,"G","ch=0-0&d=1-1"],[2,"P","ch=0-0&d=1-1"],[3,"G","ch=0-0&d=1-1"],[4,null,null],[5,null,null]]"#,
    ),
    (
        "rex field=t mode=sed 's/G/X/' | fields id, t",
        r#"id,t [[1,"XET /a?x=1 200"],[2,"POST /b 404"],[3,"XET /c 500"],[4,"nothing here"],[5,null]]"#,
    ),
    (
        "rex field=t mode=sed 's/[A-Z]/x/g' | fields id, t",
        r#"id,t [[1,"xxx /a?x=1 200"],[2,"xxxx /b 404"],[3,"xxx /c 500"],[4,"nothing here"],[5,null]]"#,
    ),
    (
        "rex field=t mode=sed 's/[a-z]/X/2' | fields id, t",
        r#"id,t [[1,"GET /a?X=1 200"],[2,"POST /b 404"],[3,"GET /c 500"],[4,"nXthing here"],[5,null]]"#,
    ),
    (
        r"rex field=t mode=sed 's/([A-Z])E/<\1>/i' | fields id, t",
        r#"id,t [[1,"<G>T /a?x=1 200"],[2,"POST /b 404"],[3,"<G>T /c 500"],[4,"nothing <h>re"],[5,null]]"#,
    ),
    (
        "rex field=t mode=sed 'y/GET/get/' | fields id, t",
        r#"id,t [[1,"get /a?x=1 200"],[2,"POSt /b 404"],[3,"get /c 500"],[4,"nothing here"],[5,null]]"#,
    ),
    (
        "rex field=t mode=sed 's/a' | fields id, t",
        "RuntimeException: Failed to optimize sed expression: s/a",
    ),
    (
        "rex field=t mode=sed 'x' | fields id, t",
        "RuntimeException: Unsupported sed pattern: x",
    ),
    (
        "rex field=t mode=sed 's|/a|b|' | fields id, t",
        "RuntimeException: Unsupported sed pattern: s|/a|b|",
    ),
    (
        r"rex field=t mode=extract '(?<v>\w+)' | fields id, v",
        r#"id,v [[1,"GET"],[2,"POST"],[3,"GET"],[4,"nothing"],[5,null]]"#,
    ),
    (
        "rex field=t 'abc' | fields id",
        "IllegalArgumentException: Rex pattern must contain at least one named capture group",
    ),
    (
        r"rex field=n '(?<v>\w+)' | fields id, v",
        "ExpressionEvaluationException: REX_EXTRACT function expects {[STRING,STRING,INTEGER]|[STRING,STRING,STRING]}, but got [LONG,STRING,STRING]",
    ),
    (
        r"rex field=t '(?<a_b>\w+)' | fields id",
        "IllegalArgumentException: Invalid capture group name 'a_b'.",
    ),
    (
        r"rex field=t '(?<v>\w+)'",
        r#"p,b,t,id,k,n,o,ts,v [[1.5,true,"GET /a?x=1 200",1,"red",5,{"a":1,"c":"x"},"2024-01-01 10:00:00","GET"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00","POST"],[null,null,"GET /c 500",3,"red",7,{"c":"y"},"2024-01-03 10:00:00","GET"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00","nothing"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00",null]]"#,
    ),
    (
        r"rex field=t '(?<k>\w+)'",
        r#"p,b,t,id,n,o,ts,k [[1.5,true,"GET /a?x=1 200",1,5,{"a":1,"c":"x"},"2024-01-01 10:00:00","GET"],[2.25,false,"POST /b 404",2,null,{"a":2},"2024-01-02 10:00:00","POST"],[null,null,"GET /c 500",3,7,{"c":"y"},"2024-01-03 10:00:00","GET"],[4.0,true,"nothing here",4,1,null,"2024-01-04 10:00:00","nothing"],[0.5,false,null,5,9,{"a":5,"c":"z"},"2024-01-05 10:00:00",null]]"#,
    ),
    (
        "replace 'red' with 'RED' in k | fields id, k",
        r#"id,k [[1,"RED"],[2,"blue"],[3,"RED"],[4,null],[5,"blue"]]"#,
    ),
    (
        "replace 'e' with 'E' in k, t | fields id, k, t",
        r#"id,k,t [[1,"rEd","GET /a?x=1 200"],[2,"bluE","POST /b 404"],[3,"rEd","GET /c 500"],[4,null,"nothing hErE"],[5,"bluE",null]]"#,
    ),
    (
        "replace 'red' with 'x', 'blue' with 'y' in k | fields id, k",
        r#"id,k [[1,"x"],[2,"y"],[3,"x"],[4,null],[5,"y"]]"#,
    ),
    (
        "replace 'r*' with 'z*' in k | fields id, k",
        r#"id,k [[1,"zed"],[2,"blue"],[3,"zed"],[4,null],[5,"blue"]]"#,
    ),
    (
        "replace '*e*' with '*_*' in k | fields id, k",
        r#"id,k [[1,"r_d"],[2,"blu_"],[3,"r_d"],[4,null],[5,"blu_"]]"#,
    ),
    (
        "replace '*e*' with 'x' in k | fields id, k",
        r#"id,k [[1,"x"],[2,"x"],[3,"x"],[4,null],[5,"x"]]"#,
    ),
    (
        "replace 'r*' with 'z**' in k | fields id, k",
        "IllegalArgumentException: Error in 'replace' command: Wildcard count mismatch - pattern has 1 wildcard(s), replacement has 2. Replacement must have same number of wildcards or none.",
    ),
    (
        "replace 'red' with '*' in k | fields id, k",
        r#"id,k [[1,"*"],[2,"blue"],[3,"*"],[4,null],[5,"blue"]]"#,
    ),
    (
        "replace '5' with '6' in n | fields id, n",
        "IllegalArgumentException: Replace command requires field of string type, but got BIGINT for field 'n'",
    ),
    (
        "replace 'red' with 'x' in zz",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "replace 'red' with 'x' in k",
        r#"p,b,t,id,k,n,o,ts [[1.5,true,"GET /a?x=1 200",1,"x",5,{"a":1,"c":"x"},"2024-01-01 10:00:00"],[2.25,false,"POST /b 404",2,"blue",null,{"a":2},"2024-01-02 10:00:00"],[null,null,"GET /c 500",3,"x",7,{"c":"y"},"2024-01-03 10:00:00"],[4.0,true,"nothing here",4,null,1,null,"2024-01-04 10:00:00"],[0.5,false,null,5,"blue",9,{"a":5,"c":"z"},"2024-01-05 10:00:00"]]"#,
    ),
    (
        "replace '' with 'x' in k | fields k",
        r#"k [["red"],["blue"],["red"],[null],["blue"]]"#,
    ),
    (
        "rex field=t mode=sed 's/0/X/' | fields id, t",
        r#"id,t [[1,"GET /a?x=1 2XX"],[2,"POST /b 4X4"],[3,"GET /c 5XX"],[4,"nothing here"],[5,null]]"#,
    ),
    (
        "rex field=t mode=sed 's/e/X/i' | fields id, t",
        r#"id,t [[1,"GXT /a?x=1 200"],[2,"POST /b 404"],[3,"GXT /c 500"],[4,"nothing hXre"],[5,null]]"#,
    ),
    (
        r"rex field=t mode=sed 's/(\d)0/<\1>/' | fields id, t",
        r#"id,t [[1,"GET /a?x=1 <2>0"],[2,"POST /b <4>4"],[3,"GET /c <5>0"],[4,"nothing here"],[5,null]]"#,
    ),
    (
        r"rex field=t mode=sed 's/(\d)0/<\1>/g' | fields id, t",
        r#"id,t [[1,"GET /a?x=1 <2>0"],[2,"POST /b <4>4"],[3,"GET /c <5>0"],[4,"nothing here"],[5,null]]"#,
    ),
    (
        r"rex field=t mode=sed 's/(\d)0/<$1>/g' | fields id, t",
        r#"id,t [[1,"GET /a?x=1 <2>0"],[2,"POST /b <4>4"],[3,"GET /c <5>0"],[4,"nothing here"],[5,null]]"#,
    ),
    (
        r"rex field=t mode=sed 's/(\d)0/<\1>/2' | fields id, t",
        r#"id,t [[1,"GET /a?x=1 200"],[2,"POST /b 404"],[3,"GET /c 500"],[4,"nothing here"],[5,null]]"#,
    ),
    (
        r"rex field=t mode=sed 's/(\d)0/<\1>/1' | fields id, t",
        r#"id,t [[1,"GET /a?x=1 <2>0"],[2,"POST /b <4>4"],[3,"GET /c <5>0"],[4,"nothing here"],[5,null]]"#,
    ),
    (
        "rex field=t mode=sed 's/0//0' | fields id, t",
        r#"id,t [[1,"GET /a?x=1 2"],[2,"POST /b 44"],[3,"GET /c 5"],[4,"nothing here"],[5,null]]"#,
    ),
    (
        "rex field=t mode=sed 's/0//x' | fields id, t",
        "RuntimeException: Failed to optimize sed expression: s/0//x",
    ),
    (
        r"rex field=t mode=sed 's/a\/b/z/g' | fields id, t",
        r"RuntimeException: Failed to optimize sed expression: s/a\/b/z/g",
    ),
    (
        "rex field=t mode=sed 'y/abc/x/' | fields id, t",
        r#"id,t [[1,"GET /x?x=1 200"],[2,"POST / 404"],[3,"GET / 500"],[4,"nothing here"],[5,null]]"#,
    ),
    (
        "rex field=t mode=sed 'y/GET/get' | fields id, t",
        "RuntimeException: Failed to optimize sed expression: y/GET/get",
    ),
    (
        "rex field=n mode=sed 's/1/2/' | fields id, n",
        "IllegalArgumentException: Rex command requires field of string type, but got BIGINT for field 'n'",
    ),
    (
        "rex field=zz mode=sed 's/1/2/' | fields id, n",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "rex field=k mode=sed 's/r/R/'",
        r#"p,b,t,id,n,o,ts,k [[1.5,true,"GET /a?x=1 200",1,5,{"a":1,"c":"x"},"2024-01-01 10:00:00","Red"],[2.25,false,"POST /b 404",2,null,{"a":2},"2024-01-02 10:00:00","blue"],[null,null,"GET /c 500",3,7,{"c":"y"},"2024-01-03 10:00:00","Red"],[4.0,true,"nothing here",4,1,null,"2024-01-04 10:00:00",null],[0.5,false,null,5,9,{"a":5,"c":"z"},"2024-01-05 10:00:00","blue"]]"#,
    ),
    (
        "parse t '(?<a>G)?.*' | fields id, a",
        r#"id,a [[1,"G"],[2,""],[3,"G"],[4,""],[5,""]]"#,
    ),
    (
        "rex field=t '(?<a>G)?(?<b>.)' | fields id, a, b",
        r#"id,a,b [[1,"G","E"],[2,null,"P"],[3,"G","E"],[4,null,"n"],[5,null,null]]"#,
    ),
    (
        r"rex field=t '(?<a>G)?(?<b>\w)' max_match=2 | fields id, a, b",
        r#"id,a,b [[1,["G"],["E","T"]],[2,null,["P","O"]],[3,["G"],["E","T"]],[4,null,["n","o"]],[5,null,null]]"#,
    ),
    (
        "rex field=t '(?<a>G)|(?<b>P)' offset_field=off | fields id, a, b, off",
        r#"id,a,b,off [[1,"G",null,"a=0-0"],[2,null,"P","b=0-0"],[3,"G",null,"a=0-0"],[4,null,null,null],[5,null,null,null]]"#,
    ),
    (
        "rex field=t '(.)(?<b>.)' offset_field=off | fields id, b, off",
        r#"id,b,off [[1,"E","b=0-0"],[2,"O","b=0-0"],[3,"E","b=0-0"],[4,"o","b=0-0"],[5,null,null]]"#,
    ),
    (
        "rex field=t '(?<b>[/])' offset_field=t | fields id, b, t",
        r#"id,b,t [[1,"/","b=4-4"],[2,"/","b=5-5"],[3,"/","b=4-4"],[4,null,null],[5,null,null]]"#,
    ),
    (
        r#"rex field=t "(?<b>\d+)" | where b > 300 | fields id, b"#,
        r#"id,b [[2,"404"],[3,"500"]]"#,
    ),
    (
        r"rex field=t '(?<b>\w+)' max_match=2 | stats count() by b",
        r#"count(),b [[1,null],[1,["GET","a"]],[1,["GET","c"]],[1,["POST","b"]],[1,["nothing","here"]]]"#,
    ),
    (
        r"rex field=t '(?<b>\w+)' max_match=-1 | fields id, b",
        r#"id,b [[1,"GET"],[2,"POST"],[3,"GET"],[4,"nothing"],[5,null]]"#,
    ),
    (
        r"rex field=t '(?P<b>\w)' | fields id, b",
        "IllegalArgumentException: Rex pattern must contain at least one named capture group",
    ),
    (
        "head 1 | fields t | grok t '%{WORD:a} %{WORD:a}'",
        r#"t,a [["GET /a?x=1 200","1"]]"#,
    ),
    (
        "head 1 | fields t | grok t '%{WORD} %{NOTSPACE} %{WORD}'",
        r#"t,WORD,NOTSPACE [["GET /a?x=1 200","GET","/a?x=1"]]"#,
    ),
    (
        "head 1 | fields t | grok t '%{IPORHOST}'",
        r#"t,IPORHOST [["GET /a?x=1 200","GET"]]"#,
    ),
    (
        "head 1 | fields t | grok t '%{IPORHOST:h}'",
        r#"t,h [["GET /a?x=1 200","GET"]]"#,
    ),
    ("head 1 | fields t | grok t '%{WORD:t}'", r#"t [["GET"]]"#),
    (
        "head 1 | fields t | grok t '%{WORD:a_b}'",
        r#"t,a_b [["GET /a?x=1 200","GET"]]"#,
    ),
    (
        "head 1 | fields t | grok t '%{WORD:UNWANTED}'",
        r#"t [["GET /a?x=1 200"]]"#,
    ),
    (
        "regex o = 'x'",
        "IllegalArgumentException: Regex command requires field of string type, but got MAP for field 'o'",
    ),
    ("regex o.c = 'x' | fields id", "id [[1]]"),
    (
        "regex b = 'x' | fields id",
        "IllegalArgumentException: Regex command requires field of string type, but got BOOLEAN for field 'b'",
    ),
    ("regex ts = '01' | fields id", "id [[1],[2],[3],[4],[5]]"),
    (
        "regex p = '01' | fields id",
        "IllegalArgumentException: Regex command requires field of string type, but got DOUBLE for field 'p'",
    ),
    (
        r"parse t '(?<verb>\w+) .*' | stats count() as c by verb",
        r#"c,verb [[1,""],[2,"GET"],[1,"POST"],[1,"nothing"]]"#,
    ),
    (
        "grok t '%{WORD:verb} %{GREEDYDATA:rest}' | sort verb, id | fields verb, rest",
        r#"verb,rest [["",""],["GET","/a?x=1 200"],["GET","/c 500"],["POST","/b 404"],["nothing","here"]]"#,
    ),
];

#[test]
fn what_the_texts_give() {
    check(SHOWN);
}
