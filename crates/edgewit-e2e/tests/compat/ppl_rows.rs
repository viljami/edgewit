//! PPL's commands on the rows of one search, as OpenSearch 3.10.1's SQL plugin answers them. ADR 0408 has what it answers
//! otherwise.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/commands/index/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    sql_full_text::line,
    sql_functions::ppl,
};

/// Commands that keep, drop, name and take apart columns.
const NAMES: &[&str] = &[
    "source=rows",
    "source=rows | table id n k",
    "source=rows | table id, n, k",
    "source=rows | table id, n k",
    "source=rows | fields id n",
    "source=rows | table - n",
    "source=rows | fields - n p",
    "source=rows | table + id n",
    "source=rows | fields o*",
    "source=rows | fields *",
    "source=rows | fields - o*",
    "source=rows | fields *s, id",
    "source=rows | fields id, i*",
    "source=rows | fields `o.a`, id",
    "source=rows | fields id, id",
    "source=rows | fields - _id",
    "source=rows | fields - o.a, o.c",
    "source=rows | fields - o.a",
    "source=rows | fields - o",
    "source=rows | fields - id, n, p, k, t, ts, b, o",
    "source=rows | rename n as m, m as q | fields id, q",
    "source=rows | rename o* as x* | fields x*",
    "source=rows | rename * as x_*",
    "source=rows | rename *s as *z | fields tz",
    "source=rows | rename k* as * | fields id",
    "source=rows | rename zz* as y*",
    "source=rows | rename zz as y",
    "source=rows | rename zz as n | fields id, p",
    "source=rows | rename n as p | fields id, p",
    "source=rows | flatten o | fields id, a, c",
    "source=rows | flatten o",
    "source=rows | flatten o as (x, y) | fields x, y",
    "source=rows | flatten n",
    "source=rows | flatten zz",
    "source=rows | fields id, o | flatten o",
    "source=rows | fields id, o.a | flatten o",
    "source=rows | eval a = 1 | flatten o | fields id, a",
    "source=rows | fields id, k | transpose",
    "source=rows | fields id, k | transpose 3",
    "source=rows | fields id, k | transpose 3 column_name='f'",
    "source=rows | fields id, k | transpose column_name='f' 2",
    "source=rows | fields id, p, b, ts | transpose 2",
    "source=rows | rename t as a, k as b | rename a as c, zz as b | fields c",
    "source=rows | rename t as a, k as b | rename a* as b* | fields id, b",
    "source=rows | rename o.a as x | fields x, o",
    "source=rows | rename o as x | fields x, x.a",
    "source=rows | rename o as x | fields x, o.a",
    "source=rows | rename _id as x | fields id, x",
    "source=rows | rename n as `new name` | fields `new name`",
    "source=rows | rename n as m k as q | fields m, q",
    "source=rows | rename k as k | fields k",
    "source=rows | fields k, *",
    "source=rows | fields t *d",
    "source=rows | fields *o*, id",
    "source=rows | fields `k*`",
    "source=rows | fields - k, o* id",
    "source=rows | rename n as `m`, `k` as z | fields m, z",
    "source=rows | flatten o.a | fields id",
    "source=rows | rename o as x | fields x.a, o.a",
];

/// Commands that order the rows, and what `reverse` turns around.
const ORDER: &[&str] = &[
    "source=rows | fields id | reverse",
    "source=rows | sort n | reverse | fields id, n",
    "source=rows | sort - n | head 3 | reverse | fields id, n",
    "source=rows | sort n | fields id | reverse",
    "source=rows | head 2 | reverse | fields id",
    "source=rows | stats count() by k | reverse",
    "source=rows | sort n | where id > 1 | reverse | fields id",
    "source=rows | sort n | eval n = 1 | reverse | fields id",
    "source=rows | sort n, id | dedup k | reverse | fields id",
    "source=rows | reverse | reverse | fields id",
    "source=rows | sort 2 n | fields id, n",
    "source=rows | sort 0 n | fields id, n",
    "source=rows | sort -1 n | fields id, n",
    "source=rows | sort n asc, p desc | fields id",
    "source=rows | sort +n, -p | fields id",
    "source=rows | sort n d | fields id",
    "source=rows | sort n a | fields id",
    "source=rows | sort 2 n desc | fields id",
    "source=rows | sort auto(n) | fields id",
    "source=rows | sort num(k) | fields id",
    "source=rows | sort str(n) | fields id",
    "source=rows | sort - str(n), id | fields id",
    "source=rows | trendline sort - id sma(2, n) as a | fields id, a",
    "source=rows | fields id, n, k | sort - n | addcoltotals | head 2",
    "source=rows | sort k, - id | head 3 | fields id, k",
    "source=rows | sort num(t) | fields id",
    "source=rows | sort - auto(k) | fields id",
    "source=rows | sort str(id) desc | fields id",
    "source=rows | sort `n` | fields id",
    "source=rows | sort - k | reverse | fields id",
    "source=rows | sort k | reverse | fields id",
    "source=rows | sort k desc | head 4 | sort id | reverse | fields id",
    "source=rows | sort id | eventstats count() as c | reverse | fields id",
    "source=rows | sort id | trendline sma(2,n) | reverse | fields id",
    "source=rows | sort - id | trendline sma(2,id) as w | reverse | fields id, w",
    "source=rows | sort id | rename id as x | reverse | fields x",
    "source=rows | sort id | addcoltotals | reverse | fields id",
    "source=rows | sort id | fillnull with 0 in id | reverse | fields id",
    "source=rows | stats count() as c by k | sort c | reverse",
    "source=rows | top k | reverse",
    "source=rows | sort id | dedup k | reverse | fields id",
    "source=rows | rename ts as `@timestamp` | reverse | fields id",
    "source=rows | eval `@timestamp` = id | reverse | fields id",
    "source=rows | reverse | reverse | reverse | fields id",
    "source=rows | head 3 | sort id | reverse | reverse | fields id",
    "source=rows | trendline sort - n sma(2, p) as w | fields id, n, w",
    "source=rows | trendline sort n sma(2, id) as w | fields id, n, w",
    "source=rows | trendline sort n desc sma(2, id) as w | fields id, n, w",
    "source=rows | grok t '%{WORD:verb} %{GREEDYDATA:rest}' | sort verb, id | fields verb, rest",
    "source=rows | sort 2 - n | reverse | fields id",
    "source=rows | sort num(o.a) | fields id",
    "source=rows | sort 3 k, id | fields id",
    "source=rows | eval ip = case(id < 2, '10.0.0.10', id < 3, '10.0.0.9', id < 4, '::1' else '9.0.0.1') | sort ip(ip) | fields ip",
    "source=rows | eval s = cast(id * 6 as string) | sort s | fields s",
    "source=rows | eval s = cast(id * 6 as string) | sort num(s) | fields s",
    "source=rows | eval s = cast(id * 6 as string) | sort - num(s) | reverse | fields s",
    "source=rows | eval s = cast(id * 6 as string) | sort auto(s) | fields s",
    "source=rows | eval m = id * 6 | sort str(m) | fields m",
];

/// Commands that read texts with patterns.
const EXTRACT: &[&str] = &[
    "source=rows | regex k = 're.*' | fields id",
    "source=rows | regex k != 'red' | fields id",
    "source=rows | regex t='GET' | fields id",
    r#"source=rows | regex k="r.d" | fields id"#,
    "source=rows | regex k='(?i)RED' | fields id",
    r"source=rows | parse t '(?<verb>\w+) (?<path>\S+)' | fields id, verb, path",
    "source=rows | parse t '(?<verb>[A-Z]+) .*' | fields verb",
    "source=rows | parse t '(?<verb>[A-Z]+)' | fields verb",
    "source=rows | parse t '(?<k>[A-Z]+) .*' | fields id, k",
    "source=rows | parse t '(?<k>[A-Z]+) .*'",
    "source=rows | parse t '.*'",
    "source=rows | parse t '('",
    "source=rows | parse upper(t) '(?<x>.).*' | fields x",
    r#"source=rows | parse t "(?<num>\d+).*" | where num > 1"#,
    r"source=rows | parse t '.* (?<num>\d+)$' | where cast(num as int) > 300 | fields id, num",
    r"source=rows | parse t '.* (?<num>\d+)$' | where num > 300 | fields id, num",
    r"source=rows | parse t '.* (?<num>\d+)$' | stats count() by num",
    "source=rows | grok t '%{WORD:verb} %{NOTSPACE:path}' | fields id, verb, path",
    "source=rows | grok t '%{WORD} %{NOTSPACE:path}' | fields id, path",
    "source=rows | grok t '%{WORD} %{NOTSPACE:path}'",
    "source=rows | grok t 'x' | fields id",
    "source=rows | rex field=t '(?<verb>[A-Z]+)' | fields id, verb",
    "source=rows | rex field=t '(?<ch>[A-Z])' max_match=2 | fields id, ch",
    "source=rows | rex field=t '(?<ch>[A-Z])' max_match=0 | fields id, ch",
    "source=rows | rex field=t max_match=2 '(?<ch>[A-Z])' | fields id, ch",
    "source=rows | rex field=t '(?<ch>[A-Z])' max_match=1 | fields id, ch",
    "source=rows | rex field=t '(?<ch>[A-Z])(?<d>.)' offset_field=off | fields id, ch, off",
    "source=rows | rex field=t mode=sed 's/G/X/' | fields id, t",
    "source=rows | rex field=t mode=sed 's/[A-Z]/x/g' | fields id, t",
    "source=rows | rex field=t mode=sed 's/[a-z]/X/2' | fields id, t",
    "source=rows | rex field=t mode=sed 'y/GET/get/' | fields id, t",
    r"source=rows | rex field=t mode=extract '(?<v>\w+)' | fields id, v",
    r"source=rows | rex field=t '(?<v>\w+)'",
    r"source=rows | rex field=t '(?<k>\w+)'",
    "source=rows | replace 'red' with 'RED' in k | fields id, k",
    "source=rows | replace 'e' with 'E' in k, t | fields id, k, t",
    "source=rows | replace 'red' with 'x', 'blue' with 'y' in k | fields id, k",
    "source=rows | replace 'r*' with 'z*' in k | fields id, k",
    "source=rows | replace '*e*' with '*_*' in k | fields id, k",
    "source=rows | replace '*e*' with 'x' in k | fields id, k",
    "source=rows | replace 'red' with '*' in k | fields id, k",
    "source=rows | replace 'red' with 'x' in k",
    "source=rows | replace '' with 'x' in k | fields k",
    "source=rows | rex field=t mode=sed 's/0/X/' | fields id, t",
    "source=rows | rex field=t mode=sed 's/e/X/i' | fields id, t",
    r"source=rows | rex field=t mode=sed 's/(\d)0/<\1>/' | fields id, t",
    r"source=rows | rex field=t mode=sed 's/(\d)0/<\1>/2' | fields id, t",
    r"source=rows | rex field=t mode=sed 's/(\d)0/<\1>/1' | fields id, t",
    "source=rows | rex field=t mode=sed 's/0//0' | fields id, t",
    "source=rows | rex field=t mode=sed 'y/abc/x/' | fields id, t",
    "source=rows | rex field=k mode=sed 's/r/R/'",
    "source=rows | parse t '(?<a>G)?.*' | fields id, a",
    "source=rows | rex field=t '(?<a>G)?(?<b>.)' | fields id, a, b",
    r"source=rows | rex field=t '(?<a>G)?(?<b>\w)' max_match=2 | fields id, a, b",
    "source=rows | rex field=t '(?<a>G)|(?<b>P)' offset_field=off | fields id, a, b, off",
    "source=rows | rex field=t '(.)(?<b>.)' offset_field=off | fields id, b, off",
    "source=rows | rex field=t '(?<b>[/])' offset_field=t | fields id, b, t",
    r#"source=rows | rex field=t "(?<b>\d+)" | where b > 300 | fields id, b"#,
    r"source=rows | rex field=t '(?<b>\w+)' max_match=-1 | fields id, b",
    r#"source=rows | head 1 | eval l='127.0.0.1 - frank [10/Oct/2000:13:55:36 -0700] "GET /a HTTP/1.0" 200 2326' | fields l | grok l '%{COMMONAPACHELOG}'"#,
    "source=rows | head 1 | fields t | grok t '%{IPORHOST}'",
    "source=rows | head 1 | fields t | grok t '%{IPORHOST:h}'",
    "source=rows | head 1 | fields t | grok t '%{WORD:t}'",
    "source=rows | head 1 | fields t | grok t '%{WORD:a_b}'",
    "source=rows | head 1 | fields t | grok t '%{WORD:UNWANTED}'",
    "source=rows | regex o.c = 'x' | fields id",
    "source=rows | regex ts = '01' | fields id",
    "source=rows | eval s = k | regex s = 'e$' | fields id, s",
    "source=rows | stats count() as c by k | regex k = 'e'",
    r"source=rows | parse t '(?<verb>\w+) .*' | stats count() as c by verb",
];

/// Commands that fill, add up and compare rows.
const BESIDE: &[&str] = &[
    "source=rows | fillnull with 0 in n | fields id, n",
    "source=rows | fillnull with 0 in n, p | fields id, n, p",
    "source=rows | fields n, p | fillnull with 0",
    "source=rows | fields n, p | fillnull with 0.5",
    "source=rows | fields n, p | fillnull with p in n",
    "source=rows | fields n, p | fillnull with p + 1 in n",
    "source=rows | fields n, k, t | fillnull using n = 0, k = 'none', t = k",
    "source=rows | fields n, k, t | fillnull using zz = 1",
    "source=rows | fields n, k, t | fillnull with 1 in zz",
    "source=rows | fields k, t | fillnull value='-' k",
    "source=rows | fields k, t | fillnull value='-' k t",
    "source=rows | fields k, t | fillnull value='-'",
    "source=rows | fields k, t | fillnull value='-' k, t",
    "source=rows | fields k, b | fillnull with true in b",
    "source=rows | fields k, ts | fillnull with 'a' in ts",
    "source=rows | fillnull with 1 in o.a | fields o.a, o",
    "source=rows | trendline sma(2, n) | fields id, n, n_trendline",
    "source=rows | trendline sma(2, n) as a | fields id, n, a",
    "source=rows | trendline wma(3, id) as w | fields id, w",
    "source=rows | trendline sma(1, id) as w | fields id, w",
    "source=rows | trendline sma(2, id) as id | fields id, n",
    "source=rows | trendline sma(9, id) as w | fields id, w",
    "source=rows | trendline sma(2, id)",
    "source=rows | fields id, n, p, k | addtotals",
    "source=rows | fields id, n, p, k | addtotals n p",
    "source=rows | fields id, n, p, k | addtotals n, p",
    "source=rows | fields id, n, p, k | addtotals fieldname='s' n p",
    "source=rows | fields id, n, p, k | addtotals col=true row=false",
    "source=rows | fields id, n, p, k | addtotals col=true",
    "source=rows | fields id, n, p, k | addtotals col=true labelfield='k' label='sum'",
    "source=rows | fields id, n, p, k | addtotals col=true labelfield='lab'",
    "source=rows | fields id, n, p, k | addtotals col=true labelfield='n'",
    "source=rows | fields id, n, p, k | addtotals row=false",
    "source=rows | fields id, n, p, k | addtotals k",
    "source=rows | fields id, n, p, k | addtotals zz",
    "source=rows | fields k | addtotals",
    "source=rows | fields id, n, p, k | addcoltotals",
    "source=rows | fields id, n, p, k | addcoltotals n",
    "source=rows | fields id, n, p, k | addcoltotals labelfield='k'",
    "source=rows | fields id, n, p, k | addcoltotals labelfield='k' label='all' n p",
    "source=rows | fields id, n, p, k | addcoltotals n p labelfield='lab' label='Total of all'",
    "source=rows | addtotals | fields id, Total",
    "source=rows | fields id, n | addtotals fieldname='n'",
    "source=rows | fields id, k | eventstats count()",
    "source=rows | fields id, k, n | eventstats min(n), max(n), count(n), distinct_count(k), dc(n)",
    "source=rows | fields id, k, n | eventstats count() as c by span(id, 2)",
    "source=rows | fields id, k, n | eventstats var_pop(n), stddev_samp(n), var_samp(n), stddev_pop(n)",
    "source=rows | fields id, n | eventstats count() as n",
    "source=rows | fields id, n | eventstats avg(n + 1) as a",
    "source=rows | fields id, k | eventstats sum(k)",
    "source=rows | addtotals col=true fieldname='s' labelfield='s' n p | fields id, s",
    "source=rows | fields n | where n > 100 | addcoltotals",
    "source=rows | fields n, p | addcoltotals labelfield='x' | addcoltotals labelfield='x'",
    "source=rows | trendline sma(2, n) wma(2, n) as w | fields id, n_trendline, w",
    "source=rows | trendline sma(2, o.a) as w | fields id, w",
    "source=rows | fields id, k | fillnull using k = upper('x')",
    "source=rows | stats count() as c by k | addcoltotals labelfield='k'",
    "source=rows | stats count() as c by k | fillnull with 'none' in k",
    "source=rows | stats count() as c by k | transpose",
    "source=rows | stats count() as c by k | eventstats sum(c) as total | eval share = c * 100 / total",
    "source=rows | table id, n | where n > 1 | stats count()",
    "source=rows | rename n* as m* | stats sum(m) as s by k",
    "source=rows | rename zz as y | stats count()",
    "source=rows | stats sum(n) as s by id",
    "source=rows | fields id, n | stats sum(n) as s by id",
    "source=rows | addtotals n | fields Total",
    "source=rows | addtotals o.a | fields Total",
    "source=rows | addcoltotals | fields id, o.a",
    "source=rows | eval s = _score | addtotals | fields Total",
    "source=rows | head 5 | stats sum(n) as s by id",
    "source=rows | eval m = n + 0 | stats sum(m) as s by id",
    "source=rows | where id = 2 | head 1 | stats sum(n), avg(n), max(n), count(n)",
    "source=rows | where id = 2 | stats sum(n), avg(n), max(n), count(n)",
    "source=rows | eventstats sum(n) as s by id | fields id, s",
];

/// What is refused, with the whole error.
const REFUSED: &[&str] = &[
    "source=rows | fields - *",
    "source=rows | fields zz*",
    "source=rows | fields - zz*",
    "source=rows | fields - id, zz",
    "source=rows | rename * as a",
    "source=rows | rename t* as *x*",
    "source=rows | sort - n, p desc | fields id",
    "source=rows | regex n='5' | fields id",
    "source=rows | regex zz='a' | fields id",
    "source=rows | parse n '(?<x>.)' | fields x",
    "source=rows | parse zz '(?<x>.).*' | fields x",
    "source=rows | parse t '(?<a_b>.).*' | fields a_b",
    "source=rows | grok t '%{WORD:verb} %{NOTSPACE:path} %{INT:code:int}' | fields id, verb, code",
    "source=rows | grok t '%{NOPE:verb}' | fields verb",
    "source=rows | grok n '%{WORD:w}' | fields w",
    "source=rows | rex field=t '(?<ch>[A-Z])' max_match=20 | fields id, ch",
    "source=rows | rex field=t 'abc' | fields id",
    r"source=rows | rex field=n '(?<v>\w+)' | fields id, v",
    r"source=rows | rex field=t '(?<a_b>\w+)' | fields id",
    "source=rows | rex field=t mode=sed offset_field=o1 's/G/X/' | fields id, t",
    "source=rows | fillnull with 0 | fields id, n",
    "source=rows | fillnull with 'x' in n",
    "source=rows | fields n, k, t | fillnull using n = 0, n = 1",
    "source=rows | fields k, t, n | fillnull value='-'",
    "source=rows | fields k, t, n | fillnull with '-'",
    "source=rows | replace 'r*' with 'z**' in k | fields id, k",
    "source=rows | replace 'red' with 'x' in k, k",
    "source=rows | trendline sma(0, id) as w | fields id, w",
    "source=rows | trendline sma(-1, id) as w | fields id, w",
    "source=rows | trendline sma(2, zz) as w | fields id, w",
    "source=rows | flatten o as (x) | fields x",
    "source=rows | fields id, k | transpose 0",
    "source=rows | fields id, k | transpose -1",
    "source=rows | fields id, k | transpose 20000",
    "source=rows | fields id, k | eventstats first(k), last(k)",
    "source=rows | fields id, n | eventstats median(n), percentile(n, 50)",
    "source=rows | fields id, n | eventstats avg(zz)",
    "source=rows | rex field=zz mode=sed 's/1/2/' | fields id, n",
    r"source=rows | rex field=t '(?P<b>\w)' | fields id, b",
    "source=rows | rename t** as x** | fields id",
    "source=rows | rename id as n, n as id | fields id, n",
    "source=rows | fields - k | fields k",
    "source=rows | fields - t* | fields t",
    "source=rows | fields id, b | fillnull with 'x' in b",
    "source=rows | fields id, o | fillnull with 'x' in o",
    "source=rows | fields id, ts | fillnull with 1 in ts",
    "source=rows | fields id, n | fillnull with null in n",
    "source=rows | fields id, n | fillnull with zz in n",
    "source=rows | eval x = null | fields id, x | fillnull with 1 in x",
    "source=rows | regex o = 'x'",
    "source=rows | regex b = 'x' | fields id",
    "source=rows | regex p = '01' | fields id",
];

/// Five documents with numbers, texts and an object, each field missing somewhere, in one shard so that they keep their order.
pub async fn put_rows(index: &str) {
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "id": {"type": "integer"}, "n": {"type": "long"}, "p": {"type": "double"}, "k": {"type": "keyword"},
        "t": {"type": "text"}, "ts": {"type": "date"}, "b": {"type": "boolean"},
        "o": {"properties": {"a": {"type": "long"}, "c": {"type": "keyword"}}},
    }}});
    let docs = [
        json!({"id": 1, "n": 5, "p": 1.5, "k": "red", "t": "GET /a?x=1 200", "ts": "2024-01-01T10:00:00Z", "b": true,
               "o": {"a": 1, "c": "x"}}),
        json!({"id": 2, "p": 2.25, "k": "blue", "t": "POST /b 404", "ts": "2024-01-02T10:00:00Z", "b": false, "o": {"a": 2}}),
        json!({"id": 3, "n": 7, "k": "red", "t": "GET /c 500", "ts": "2024-01-03T10:00:00Z", "o": {"c": "y"}}),
        json!({"id": 4, "n": 1, "p": 4.0, "t": "nothing here", "ts": "2024-01-04T10:00:00Z", "b": true}),
        json!({"id": 5, "n": 9, "p": 0.5, "k": "blue", "ts": "2024-01-05T10:00:00Z", "b": false, "o": {"a": 5, "c": "z"}}),
    ];
    put_docs(index, &body, &docs).await;
}

/// Creates `index` with `docs`, each under its place as its id.
pub async fn put_docs(index: &str, body: &Value, docs: &[Value]) {
    let created = put_index(index, Some(body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    for (at, doc) in docs.iter().enumerate() {
        let path = format!("/{index}/_doc/{}", at + 1);
        let (status, _) = call("PUT", &path, Some(&doc.to_string())).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    ok("POST", &format!("/{index}/_refresh"), None).await;
}

/// The columns' names.
pub fn names(body: &Value) -> String {
    let columns = body["schema"].as_array().into_iter().flatten();
    let names: Vec<&str> = columns
        .filter_map(|column| column["name"].as_str())
        .collect();
    names.join(",")
}

#[rstest]
#[case::names("ppl_names_columns", NAMES)]
#[case::order("ppl_orders_rows", ORDER)]
#[case::extract("ppl_reads_texts", EXTRACT)]
#[case::beside("ppl_reads_rows_together", BESIDE)]
#[case::refused("ppl_refuses_commands", REFUSED)]
#[tokio::test]
async fn commands_on_rows(#[case] name: &str, #[case] queries: &[&str]) {
    let index = unique_name("ppl-rows");
    put_rows(&index).await;
    let mut answers = Vec::new();
    for query in queries {
        let answer = ppl(&query.replacen("rows", &index, 1)).await;
        answers.push(format!(
            "{query}\n    {}\n    {}",
            names(&answer.1),
            line(&answer)
        ));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(name, answers.join("\n").replace(&index, "rows"));
}
