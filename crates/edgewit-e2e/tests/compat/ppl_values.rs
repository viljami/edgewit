//! PPL's commands that make rows and values: `makeresults`, `convert`, `fieldformat`, `spath`, `foreach`, `xyseries`,
//! `timewrap` and `describe`, as OpenSearch 3.10.1's SQL plugin answers them. ADR 0416 has what it answers otherwise.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/commands/index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, unique_name},
    ppl_rows::{names, put_docs},
    sql_full_text::line,
    sql_functions::ppl,
};

/// Values as numbers and times, and texts around them.
const CONVERT: &[&str] = &[
    "source=fx | sort id | convert num(k) | fields id, k",
    "source=fx | sort id | convert auto(id), num(n) as m | fields id, n, m",
    "source=fx | sort id | convert auto(ts) | fields id, ts",
    "source=fx | sort id | convert ctime(id) | fields id",
    "source=fx | sort id | convert ctime(n) as c, mktime(k) as m | fields id, c, m",
    r#"source=fx | sort id | convert timeformat="%Y-%m-%d" ctime(id) as c, mktime(ts) as m | fields id, c, m"#,
    "source=fx | sort id | convert none(id) as c | fields id, c",
    "source=fx | sort id | convert none(id) | fields id",
    "source=fx | sort id | convert none(id) as id | fields id",
    "source=fx | sort id | convert num(id) as n | fields id, n",
    "source=fx | sort id | convert num(id) as x, num(n) as x | fields id, x",
    "source=fx | sort id | convert num(id) as x, num(id) as y | fields id, x",
    "source=fx | sort id | convert NUM(id) as x | fields id, x",
    "source=fx | sort id | convert num(id) as `a b` | fields id, `a b`",
    "source=fx | sort id | convert num(tags) as t, num(ip) as i | fields id, t, i",
    "source=fx | sort id | convert num(id) as x num(n) as y | fields id, x, y",
    "source=fx | sort id | convert num(n)",
    "source=fx | sort id | fields id, n, k | convert num(n) as m, auto(id)",
    "source=fx | sort id | fields id | fieldformat x = id * 2",
    r#"source=fx | sort id | fields id | fieldformat x = "a".tostring(id, "hex")"#,
    r#"source=fx | sort id | fields id | fieldformat x = tostring(id, "hex")." b""#,
    "source=fx | sort id | fields id | fieldformat x = id + 1, y = x + 1",
    r#"source=fx | sort id | fields id, k | fieldformat k = concat(k, "z")"#,
];

/// The values of a JSON text by their paths.
const SPATH: &[&str] = &[
    "source=fx | sort id | spath input=j | fields id, j",
    "source=fx | sort id | spath input=j output=o | fields id, o",
    "source=fx | sort id | spath input=j output=o path=a.b | fields id, o",
    "source=fx | sort id | spath input=j path=a.b | fields id, `a.b`",
    "source=fx | sort id | spath input=j path=a.b | fields id, a.b",
    "source=fx | sort id | fields id, j | spath input=j path=a.b",
    "source=fx | sort id | fields id, j | spath path=a input=j",
    "source=fx | sort id | fields id, j | spath input=j a.b",
    "source=fx | sort id | fields id, j | spath a.b input=j",
    r#"source=fx | sort id | fields id, j | spath input=j path="a.b""#,
    "source=fx | sort id | fields id, j | spath input=j path='a{}.b' output=x",
    "source=fx | sort id | fields id, j | spath path=a",
    "source=fx | sort id | fields id, j | spath",
    "source=fx | sort id | fields id, j | spath input=zz",
    "source=fx | sort id | fields id, j | spath input=id",
    "source=fx | sort id | fields id, j | spath input=j output=o | eval r = o.a.b | fields r",
    "source=fx | sort id | fields id, j | spath input=j output=o | eval r = o.`a.b` | fields r",
    "source=fx | sort id | fields id, j | spath input=j output=o | eval r = typeof(o) | fields r",
    "source=fx | sort id | fields id, j | spath input=j output=o | where o.a.b = 1 | fields id",
    "source=fx | sort id | fields id, j | spath input=j | stats count() by j.a.b",
    r#"source=fx | sort id | head 1 | eval j = '{"a":{"b":1,"c":[1,2,{"d":5}],"e":null,"f":true,"g":1.50},"h":"x","i":[],"k":{},"l":[{"m":1},{"m":2}],"n":[[1,2],[3]]}' | spath input=j | fields j"#,
    r#"source=fx | sort id | head 1 | eval j = '{"a.b":1,"a":{"b":2}}' | spath input=j | fields j"#,
    r#"source=fx | sort id | head 1 | eval j = '{"a":1,"a":2}' | spath input=j | fields j"#,
    "source=fx | sort id | head 1 | eval j = '5' | spath input=j | fields j",
    r#"source=fx | sort id | head 1 | eval j = '{"a":1' | spath input=j | fields j"#,
    r#"source=fx | sort id | head 1 | eval j = '[{"a":1},{"a":"x"}]' | spath input=j | fields j"#,
    "source=fx | sort id | head 1 | eval j = '{}' | spath input=j | fields j",
    "source=fx | sort id | head 1 | eval j = 'null' | spath input=j | fields j",
];

/// Rows that a query brings itself.
const MADE: &[&str] = &[
    "makeresults | eval x = 1 | fields x",
    "makeresults count=3 | eval x = 1 | fields x",
    "| makeresults count=2 | eval x = 1 | fields x",
    "makeresults count=0",
    "makeresults count=-2",
    "makeresults count=5001",
    "makeresults count=99999999999",
    "makeresults | eval t = typeof(@timestamp) | fields t",
    "makeresults format=json",
    "makeresults data='[]'",
    "makeresults format=json data='[]'",
    r#"makeresults format=json data='[{"a":1,"b":"x"},{"a":"z","c":[1,{"q":2}]}]' | fields - @timestamp"#,
    r#"makeresults format=json data='[{"a":1},{"a":2}]' | stats sum(a), count(@timestamp)"#,
    r#"makeresults format=json data='[{"a":null}]'"#,
    "makeresults format=json data='[1]'",
    r#"makeresults format=json data='{"a":1}'"#,
    r#"makeresults format=json data='[{"a":12345678901234567890}]' | fields a"#,
    r#"makeresults format=json data='[{"@timestamp":"x","a":1}]'"#,
    r#"makeresults format=json data='[{"a":{"b":1}}]' | fields a"#,
    r"makeresults format=csv data='a,b\n1,2'",
    "makeresults format=csv data='a,a,a\n1,2,3'",
    "makeresults format=csv data='a\n1,2'",
    "makeresults format=csv data='a:int\nx'",
    "makeresults format=csv data='a:boolean\nx'",
    "makeresults format=csv data='a:date\nx'",
    "makeresults format=csv data='a:zz\nx'",
    "makeresults format=csv data=''",
    "makeresults format=csv data=',b\n1,2'",
    "makeresults format=csv data='a\n\"x'",
    "makeresults format=csv data='a'",
    "makeresults count=2 format=csv data='a\n1' ",
    "makeresults count=2 | streamstats count() as c | eval y = c * 2 | fields c, y",
    r#"makeresults format=json data='[{"a":1,"b":"x"},{"a":3,"b":"y"},{"a":3,"b":"z"}]' | stats count() as c by a | sort - a"#,
    r#"makeresults format=json data='[{"a":1,"b":"x"}]' | where a > 0 | head 1 | fields b"#,
];

/// The same for several fields, or for each value of a list.
const FOREACH: &[&str] = &[
    "source=fx | sort id | fields id, n | foreach id n [eval <<FIELD>> = <<FIELD>> * 10]",
    "source=fx | sort id | fields id, n | foreach * [eval <<FIELD>>_x = <<FIELD>> + 1]",
    "source=fx | sort id | fields id, n | foreach * [eval x_<<MATCHSTR>> = <<FIELD>> + 1]",
    "source=fx | sort id | fields id, n | eval a_1 = 1, a_2 = 2 | foreach a_* [eval b_<<MATCHSTR>> = <<FIELD>> * 2]",
    "source=fx | sort id | fields id | eval a_1_x = 1, a_2_y = 2 | foreach a_*_* [eval <<MATCHSEG2>><<MATCHSEG1>> = <<FIELD>> * 2]",
    "source=fx | sort id | fields id, n | eval t = 0 | foreach id n [eval t = t + <<FIELD>>]",
    "source=fx | sort id | fields id, n | eval t = 0 | foreach mode=multifield id n [eval t = t + <<FIELD>>]",
    "source=fx | sort id | fields id, n | foreach zz [eval <<FIELD>> = 1]",
    "source=fx | sort id | fields id, n | foreach id [eval x = '<<FIELD>>']",
    r#"source=fx | sort id | fields id, n | foreach id [eval x = "<<FIELD>>"]"#,
    r#"source=fx | sort id | fields id, n | foreach i* [eval x = "<<MATCHSTR>>"]"#,
    "source=fx | sort id | fields id, n | foreach i* [eval x = <<MATCHSTR>>]",
    "source=fx | sort id | fields id, n | foreach fieldstr=f id n [eval f = f + 1]",
    "source=fx | sort id | fields id, n | foreach fieldstr=F id n [eval <<F>> = <<F>> + 1]",
    "source=fx | sort id | fields id, n | foreach matchstr=m i* [eval <<m>>q = <<FIELD>> + 1]",
    "source=fx | sort id | fields id, n | foreach id n [eval a = <<FIELD>>, b = a + 1]",
    "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=multivalue l [eval t = t + <<ITEM>>]",
    "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=multivalue l [eval t = t + <<ITEM>> * id]",
    "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=multivalue l [eval t = t + <<ITER>>]",
    "source=fx | sort id | fields id | eval l = array('a', 'b'), t = '' | foreach mode=multivalue l [eval t = concat(t, <<ITEM>>)]",
    "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach l [eval t = t + <<ITEM>>]",
    "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=multivalue itemstr=v l [eval t = t + v]",
    "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0, u = 1 | foreach mode=multivalue l [eval t = t + <<ITEM>>, u = u * <<ITEM>>]",
    "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0, u = 1 | foreach mode=multivalue l [eval t = t + <<ITEM>>, u = t]",
    "source=fx | sort id | fields id | eval l = array(1, 2, 3) | foreach mode=multivalue l [eval t = <<ITEM>>]",
    "source=fx | sort id | fields id | eval t = 0 | foreach mode=multivalue id [eval t = t + <<ITEM>>]",
    r#"source=fx | sort id | fields id | eval t = 0 | foreach mode=json_array "[1,2,3]" [eval t = t + <<ITEM>>]"#,
    "source=fx | sort id | fields id | eval t = 0 | foreach mode=json_array json_array(1,2,3) [eval t = t + <<ITEM>>]",
    "source=fx | sort id | fields id | eval t = 0 | foreach mode=json_array json_array(1,'a') [eval t = t + <<ITEM>>]",
    "source=fx | sort id | fields id, j | eval t = 0 | foreach mode=json_array j [eval t = t + <<ITEM>>]",
    "source=fx | sort id | fields id, j | eval t = '' | foreach mode=json_array j [eval t = concat(t, <<ITEM>>)]",
    "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=auto_collections l [eval t = t + <<ITEM>>]",
    "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=auto_collections [eval t = t + <<ITEM>>]",
    "source=fx | sort id | fields id | eval t = 0 | foreach mode=auto_collections [eval t = t + <<ITEM>>]",
    "source=fx | sort id | fields id | eval l = array(1), m = array(2), t = 0 | foreach mode=multivalue l m [eval t = t + <<ITEM>>]",
    "source=fx | sort id | fields id | foreach mode=bad id [eval t = 1]",
    "source=fx | sort id | fields id | foreach [eval t = 1]",
    "source=fx | sort id | fields id | foreach id [eval <<ZZ>> = 1]",
    "source=fx | sort id | fields id | foreach id [eval a = <<ZZ>>]",
    "source=fx | sort id | fields id, n, k | foreach n k [eval <<FIELD>>_null = isnull(<<FIELD>>)]",
    "source=fx | sort id | fields id | eval l = array(1, null, 3), t = 0 | foreach mode=multivalue l [eval t = t + <<ITEM>>]",
    "source=fx | sort id | fields id | eval l = array(1, 2, 3), t = 0 | foreach mode=multivalue l [eval t = if(<<ITEM>> > 1, t + 1, t)]",
    r#"source=fx | sort id | fields id | eval t = 0 | foreach mode=json_array "[1,\"a\"]" [eval t = t + <<ITEM>>]"#,
];

/// Long tables as wide ones, and what is known of an index.
const SERIES: &[&str] = &[
    r#"source=fx | fields id, k, n | xyseries id k in ("blue") n"#,
    "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries h s in (\"200\", \"500\") c",
    "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries h s in (\"200\", \"500\") c, b",
    "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries sep=\"-\" h s in (\"200\", \"500\") c, b",
    "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries format=\"$AGG$_$VAL$\" h s in (\"200\", \"500\") c, b",
    "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries format=\"x\" h s in (\"200\", \"500\") c, b",
    "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries h s in (\"200\", \"500\") c b",
    "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries h c in (\"5\", \"7\") b",
    "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries h s in (\"200\") h",
    "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | xyseries h s in (\"200\", \"200\") c",
    "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\n,200,9,3' | xyseries h s in (\"200\") c",
    "makeresults format=csv data='h,s,c:int,b:int\na,200,5,50\na,500,1,10\nb,200,7,70\nb,404,2,20\na,200,9,3' | stats sum(c) as c by h, s | xyseries h s in (\"200\", \"500\", \"404\") c",
    "show datasources",
    "show datasources | fields DATASOURCE_NAME",
    "describe fx | fields TABLE_NAME, COLUMN_NAME, TYPE_NAME, ORDINAL_POSITION | sort COLUMN_NAME",
    "describe fx | where TYPE_NAME = 'keyword' or TYPE_NAME = 'string' | stats count()",
];

/// Periods over one another.
const WRAP: &[&str] = &[
    "source=tw | where @timestamp >= '2024-07-01' and @timestamp <= '2024-07-03 23:59:59' | timechart span=6h sum(n) | timewrap 1d",
    "source=tw | where @timestamp >= '2024-07-01 00:00:00' and @timestamp <= '2024-07-02 12:00:00' | timechart span=6h sum(n) | timewrap 1day",
    "source=tw | where @timestamp >= '2024-07-01 00:00:00' and @timestamp < '2024-07-04 00:00:00' | timechart span=6h sum(n) | timewrap 1d",
    "source=tw | where @timestamp >= '2024-07-01 00:00:00' and @timestamp < '2024-07-03 00:00:00' | timechart span=6h sum(n) | timewrap 1d series=short",
    r#"source=tw | where @timestamp >= '2024-07-01 00:00:00' and @timestamp < '2024-07-03 00:00:00' | timechart span=6h sum(n) | timewrap 1d series=exact time_format="%Y-%m-%d""#,
    "source=tw | where @timestamp >= '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) | timewrap 2d",
    "source=tw | where @timestamp >= '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) | timewrap 2d series=short",
    "source=tw | where @timestamp < '2024-07-05 00:00:00' and @timestamp > '2024-07-01 00:00:00' | timechart span=6h sum(n) by h | timewrap 1d",
    "source=tw | where @timestamp < '2024-07-05 00:00:00' and @timestamp > '2024-07-01 00:00:00' | timechart span=6h count() | timewrap 1d",
    "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 1mon",
    "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 1month",
    "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 1M",
    "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 1q",
    "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 1y",
    "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 1year",
    "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 2y",
    "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1month sum(n) | timewrap 1y",
    "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1h sum(n) | timewrap 1w",
    "source=tw | where '2024-07-05 00:00:00' > @timestamp and @timestamp > '2024-07-01 00:00:00' | timechart span=6h sum(n) | timewrap 1d",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' | where @timestamp < '2024-07-05 00:00:00' | where @timestamp < '2024-07-06 00:00:00' | timechart span=6h sum(n) | timewrap 1d",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and (@timestamp < '2024-07-04 00:00:00' or n = 1) | timechart span=6h sum(n) | timewrap 1000y",
    "source=tw | where @timestamp > '2024-07-01T00:00:00Z' and @timestamp < '2024-07-05T00:00:00Z' | timechart span=6h sum(n) | timewrap 1d",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) | timewrap 1d | fields @timestamp",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) | timewrap 1d | head 2",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d | eval x = 1",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d | sort - @timestamp",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | sort @timestamp | fields @timestamp, n | timewrap 1d",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | stats sum(n) as s by span(@timestamp, 6h) as t | fields t, s | timewrap 1d",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1ms",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d SERIES=SHORT align=end",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d series=short series=relative",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1000y align=now",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-03 00:00:00' | timechart span=6h sum(n) as s | timewrap 1h",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-03 00:00:00' | timechart span=10m sum(n) as s | timewrap 720m",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-02 00:00:00' | timechart span=6h sum(n) as s | timewrap 21600s",
    "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05' | timechart span=6h sum(n) as s | timewrap 100000d",
];

/// Rows with a list, an address, an exact time and JSON texts.
fn mixed() -> (Value, Vec<Value>) {
    let word = json!({"type": "keyword"});
    let fields = json!({
        "id": {"type": "integer"}, "n": {"type": "long"}, "k": word, "tags": word, "ip": {"type": "ip"},
        "ts": {"type": "date"}, "j": word,
    });
    let docs = vec![
        json!({"id": 1, "n": 5, "k": "blue", "tags": ["x", "y"], "ip": "10.1.1.1", "ts": "2024-01-02T03:04:05Z",
               "j": r#"{"a":{"b":1}}"#}),
        json!({"id": 2, "k": "", "tags": "z", "ip": "192.168.0.1", "ts": "2024-07-02T13:04:05.123Z", "j": "[1,2]"}),
        json!({"id": 3, "n": -7}),
    ];
    (fields, docs)
}

/// Numbers of three days, and of other months and years.
fn months() -> (Value, Vec<Value>) {
    let times = [
        "2024-07-01T00:00:00Z",
        "2024-07-01T06:10:00Z",
        "2024-07-01T12:30:00Z",
        "2024-07-02T06:20:00Z",
        "2024-07-02T18:00:00Z",
        "2024-07-03T00:00:05Z",
        "2024-07-03T12:45:00Z",
        "2024-06-15T06:00:00Z",
        "2024-02-29T12:00:00Z",
        "2023-07-02T06:00:00Z",
        "2023-01-31T23:59:59Z",
    ];
    let docs = times.iter().zip(1..).map(|(time, n)| {
        let h = if n % 2 == 1 { "a" } else { "b" };
        json!({"@timestamp": time, "h": h, "n": n})
    });
    let fields = json!({
        "@timestamp": {"type": "date"}, "h": {"type": "keyword"}, "n": {"type": "integer"},
    });
    (fields, docs.collect())
}

#[rstest]
#[case::convert("ppl_converts_values", "fx", CONVERT)]
#[case::spath("ppl_reads_json_by_paths", "fx", SPATH)]
#[case::made("ppl_makes_rows", "fx", MADE)]
#[case::foreach("ppl_does_the_same_for_each", "fx", FOREACH)]
#[case::series("ppl_widens_tables", "fx", SERIES)]
#[case::wrap("ppl_lays_periods_over_one_another", "tw", WRAP)]
#[tokio::test]
async fn rows_and_values(#[case] name: &str, #[case] kept: &str, #[case] queries: &[&str]) {
    let index = unique_name(&format!("ppl-{kept}"));
    let (fields, docs) = if kept == "fx" { mixed() } else { months() };
    let mapping = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": fields}});
    put_docs(&index, &mapping, &docs).await;
    let mut answers = Vec::new();
    for query in queries {
        let asked = query
            .replace(&format!("source={kept}"), &format!("source={index}"))
            .replace(&format!("describe {kept}"), &format!("describe {index}"));
        let answer = ppl(&asked).await;
        answers.push(format!(
            "{query}\n    {}\n    {}",
            names(&answer.1),
            line(&answer)
        ));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(name, answers.join("\n").replace(&index, kept));
}
