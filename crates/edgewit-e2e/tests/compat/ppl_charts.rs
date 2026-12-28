//! PPL's commands for charts and lists, and what SQL and PPL show of fields with several values, as OpenSearch 3.10.1's SQL
//! plugin answers them. ADR 0414 has what it answers otherwise.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/commands/index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, unique_name},
    ppl_rows::{names, put_docs},
    sql::sql,
    sql_full_text::line,
    sql_functions::ppl,
};

/// Aggregates of each row with those before it.
const STREAM: &[&str] = &[
    "source=events | streamstats count() | fields id, `count()`",
    "source=events | sort id | streamstats count() as c, sum(n) as s, avg(n) as a, min(n), max(n) | fields id, c, s, a, `min(n)`, `max(n)`",
    "source=events | sort id | streamstats sum(n) as s by k | fields id, k, s",
    "source=events | sort id | streamstats bucket_nullable=false sum(n) as s by k | fields id, k, s",
    "source=events | sort id | streamstats current=false sum(n) as s, count() as c | fields id, s, c",
    "source=events | sort id | streamstats window=2 sum(n) as s | fields id, s",
    "source=events | sort id | streamstats window=2 current=false sum(n) as s | fields id, s",
    "source=events | sort id | streamstats window=2 global=false sum(n) as s by h | fields id, h, s",
    "source=events | sort id | streamstats window=2 global=false current=false sum(n) as s by h | fields id, h, s",
    "source=events | sort id | streamstats window=0 sum(n) as s | fields id, s",
    "source=events | sort id | streamstats reset_before=(n > 35) sum(n) as s | fields id, n, s",
    "source=events | sort id | streamstats reset_after=(n > 35) sum(n) as s | fields id, n, s",
    "source=events | sort id | streamstats reset_after=(n > 35) reset_before=n=20 sum(n) as s by h | fields id, h, n, s",
    "source=events | sort id | streamstats window=2 reset_after=(n > 35) sum(n) as s by h | fields id, h, n, s",
    "source=events | sort id | streamstats distinct_count(k) as d, dc(h) | fields id, d, `dc(h)`",
    "source=events | sort id | streamstats stddev_samp(n), var_pop(n) | fields id, `stddev_samp(n)`, `var_pop(n)`",
    "source=events | sort id | streamstats earliest(k), latest(k) | fields id, `earliest(k)`, `latest(k)`",
    "source=events | sort id | streamstats sum(n) as n | fields id, n, n0",
    "source=events | sort id | streamstats row_number() as r | fields id, r",
    "source=events | sort id | streamstats min(k), max(@timestamp) | fields id, `min(k)`, `max(@timestamp)`",
    "source=events | sort id | streamstats count(b) as c, count(n) by b | fields id, b, c, `count(n)`",
    "source=events | sort id | head 4 | streamstats count() as c | where c > 2 | fields id, c",
    "source=events | sort id | streamstats window=2 reset_before=n=40 sum(n) as s | fields id, s",
    "source=events | sort id | streamstats current=false reset_after=n=40 count() as s | fields id, s",
    "source=events | sort id | streamstats window=2 global=false reset_after=n=40 count() as s by h | fields id, h, s",
    "source=events | sort id | streamstats window=3 reset_after=n=40 count() as s by k | fields id, k, s",
    "source=events | sort id | streamstats bucket_nullable=false reset_after=n=40 count() as s by k | fields id, k, s",
    "source=events | sort id | eventstats earliest(k), latest(n), row_number() by h | fields id, h, `earliest(k)`, `latest(n)`, `row_number()`",
    "source=events | sort id | streamstats latest(k) as l | fields id, l",
    "source=events | stats earliest(k), latest(k) by h",
    "source=events | sort id | streamstats window=2 current=true global=true bucket_nullable=true count() | fields id, `count()`",
    "source=events | sort id | streamstats global=true window=2 current=true count() | fields id, `count()`",
    "source=events | sort id | streamstats window=2 window=3 count() | fields id, `count()`",
    "source=events | stats count() as c by k | streamstats sum(c) as t",
    "source=events | sort id | streamstats sum(p) as s | fields id, s",
    "source=events | sort id | streamstats avg(t) | fields id",
    "source=events | sort id | streamstats sum(n + 1) as s | fields id, s",
    "source=events | sort id | streamstats sum(o.a) as s by o.a | fields id, s",
    "source=events | sort id | fields id, h, k, n | streamstats window=2 sum(n) as s, count() as c by h",
    "source=events | sort id | fields id, h, k, n | streamstats window=3 current=false sum(n) as s, count(k) as c by h",
    "source=events | sort id | fields id, h, k, n | streamstats window=3 bucket_nullable=false count() as s by k",
    "source=events | sort id | fields id, h, k, n | streamstats window=3 count() as s by k",
    "source=events | stats latest(n) by h",
    "source=events | stats latest(n), earliest(p)",
    "source=events | eval q = n | stats latest(q) by h",
    "source=events | where id = 8 | stats latest(k), count()",
    "source=events | sort id | eventstats latest(k, id) as a, earliest(n, k) as b | fields id, a, b",
];

/// Numbers put into ranges, and times into steps.
const BIN: &[&str] = &[
    "source=events | bin n | fields id, n",
    "source=events | bin n as m | fields id, n, m",
    "source=events | bin n span=10 | fields id, n",
    "source=events | bin n span=7 | fields id, n",
    "source=events | bin n span=2.5 | fields id, n",
    "source=events | bin p span=10 | fields id, p",
    "source=events | bin p span=2.5 | fields id, p",
    "source=events | bin p span=0.1 | fields id, p",
    "source=events | bin n bins=3 | fields id, n",
    "source=events | bin n bins=10 | fields id, n",
    "source=events | bin n bins=2 | fields id, n",
    "source=events | bin n bins=100 | fields id, n",
    "source=events | bin p bins=5 | fields id, p",
    "source=events | bin n minspan=5 | fields id, n",
    "source=events | bin n minspan=15 | fields id, n",
    "source=events | bin n minspan=150 | fields id, n",
    "source=events | bin p minspan=15 | fields id, p",
    "source=events | bin n start=0 end=1000 | fields id, n",
    "source=events | bin n start=0 end=50 | fields id, n",
    "source=events | bin n start=0 | fields id, n",
    "source=events | bin n end=1000 | fields id, n",
    "source=events | bin n bins=5 start=0 end=1000 | fields id, n",
    "source=events | bin n minspan=5 start=0 end=1000 | fields id, n",
    "source=events | bin n span=log10 | fields id, n",
    "source=events | bin n span=2log10 | fields id, n",
    "source=events | bin n span=log2 | fields id, n",
    "source=events | bin n span=1.5log3 | fields id, n",
    "source=events | bin p span=log10 | fields id, p",
    "source=events | bin @timestamp span=1h | fields id, `@timestamp`",
    "source=events | bin @timestamp span=1m | fields id, `@timestamp`",
    "source=events | bin @timestamp span=30s | fields id, `@timestamp`",
    "source=events | bin @timestamp span=7m | fields id, `@timestamp`",
    "source=events | bin @timestamp span=1d | fields id, `@timestamp`",
    "source=events | bin @timestamp span=2mon | fields id, `@timestamp`",
    "source=events | bin @timestamp span=1M | fields id, `@timestamp`",
    "source=events | bin @timestamp span=500ms | fields id, `@timestamp`",
    "source=events | bin @timestamp span=5cs | fields id, `@timestamp`",
    "source=events | bin @timestamp span=5ds | fields id, `@timestamp`",
    "source=events | bin @timestamp span=5us | fields id, `@timestamp`",
    "source=events | bin @timestamp span=7h aligntime=earliest | fields id, `@timestamp`",
    "source=events | bin @timestamp span=7h aligntime=latest | fields id, `@timestamp`",
    "source=events | bin @timestamp span=7h aligntime=1500000000 | fields id, `@timestamp`",
    "source=events | bin @timestamp span=7h aligntime='2024-01-01 03:00:00' | fields id, `@timestamp`",
    "source=events | bin @timestamp span=7h aligntime='@d+3h' | fields id, `@timestamp`",
    "source=events | bin @timestamp | fields id, `@timestamp`",
    "source=events | bin @timestamp span=10 | fields id, `@timestamp`",
    "source=events | bin k span=10 | fields id, k",
    "source=events | bin k | fields id, k",
    "source=events | bin t span=10 | fields id, t",
    "source=events | bin n span=1h | fields id, n",
    "source=events | bin n span=0 | fields id, n",
    "source=events | bin n span=10 bins=3 minspan=4 | fields id, n",
    "source=events | bin n span=50 | stats count() by n",
    "source=events | bin n span=100000000 | fields id, n",
    "source=events | eval m = '15' | bin m span=10 | fields id, m",
    "source=events | stats count() as c by k | bin c span=2",
    "source=events | bin n span=10 AS q | fields id, n, q",
    "source=events | bin n span=10m | fields id, n",
    "source=events | bin @timestamp span=0h | fields id, `@timestamp`",
    "source=events | bin @timestamp span=7m aligntime='@d-1m' | fields id, `@timestamp`",
    "source=events | bin @timestamp span=2d aligntime='@d+3h' | fields id, `@timestamp`",
    "source=events | bin n span=10 aligntime=5 | fields id, n",
    "source=events | bin n minspan=0 | fields id, n",
    "source=events | bin n start=-50 end=100 | fields id, n",
    "source=events | bin n start=0.5 end=10.5 | fields id, n",
    "source=events | where id = 1 | bin n bins=3 | fields id, n",
    "source=events | where id > 100 | bin n | fields id, n",
    "source=events | eval w = p / 1000 | bin w span=0.001 | fields id, w",
    "source=events | eval w = p / 1000 | bin w | fields id, w",
    "source=events | eval w = n * 1000000 | bin w | fields id, w",
    "source=events | bin @timestamp span=1M as z | fields id, z",
    "source=events | bin n span=10 | sort n | fields n",
    "source=events | bin n end=10 start=0 as z | fields z",
];

/// Groups over one field, and by the values of another.
const CHART: &[&str] = &[
    "source=events | chart count() by h",
    "source=events | chart count() over h",
    "source=events | chart sum(n) by h, k",
    "source=events | chart sum(n) over h by k",
    "source=events | chart sum(n) as s over h by k",
    "source=events | chart limit=1 sum(n) over h by k",
    "source=events | chart limit=top1 sum(n) over h by k",
    "source=events | chart limit=bottom1 sum(n) over h by k",
    "source=events | chart limit=1 useother=false sum(n) over h by k",
    "source=events | chart limit=1 otherstr='rest' nullstr='none' sum(n) over h by k",
    "source=events | chart usenull=false sum(n) over h by k",
    "source=events | chart limit=0 sum(n) over h by k",
    "source=events | chart limit=1 avg(n) over h by k",
    "source=events | chart limit=1 count() over h by k",
    "source=events | chart limit=1 max(n) over h by k",
    "source=events | chart limit=1 min(n) over h by k",
    "source=events | chart limit=1 dc(id) over h by k",
    "source=events | chart limit=1 stddev_samp(n) over h by k",
    "source=events | chart count() over h by b",
    "source=events | chart count() over b by n",
    "source=events | chart count()",
    "source=events | chart sum(n) over h by k limit=1",
    "source=events | chart sum(n) over h by k | where k = 'a'",
    "source=events | chart usenull=true count() over k",
    "source=events | chart usenull=false count() over k",
    "source=events | chart limit=-1 count() over h by k",
    "source=events | chart count() over h by p",
    "source=events | chart limit=1 avg(p) over b by k",
    "source=events | chart limit=2 sum(n) over k by k",
    "source=events | chart limit=1 latest(n) over h by k",
    "source=events | chart limit=0 sum(n) over h by b",
    "source=events | chart count() over h limit=1 useother=false",
    "source=events | chart count() over h by h",
    "source=events | bin n span=50 | chart sum(p) over n by h",
    "source=events | stats count() as c, sum(n) by h | chart max(c) over h",
];

/// Groups by steps of time.
const TIMECHART: &[&str] = &[
    "source=events | timechart count()",
    "source=events | timechart span=1h count()",
    "source=events | timechart span=1h count() by h",
    "source=events | timechart span=1h sum(n) by k limit=1",
    "source=events | timechart span=1h limit=1 sum(n) by k",
    "source=events | timechart span=1h limit=1 useother=false sum(n) by k",
    "source=events | timechart span=1d avg(n) as a by h",
    "source=events | timechart span=1d avg(n) as a",
    "source=events | timechart span=1m per_second(n)",
    "source=events | timechart span=1m per_minute(n) by h",
    "source=events | timechart span=1h per_hour(n)",
    "source=events | timechart span=10m per_hour(n) as r",
    "source=events | timechart span=1mon count()",
    "source=events | timechart span=1w count()",
    "source=events | timechart span=1q count()",
    "source=events | timechart span=1y count()",
    "source=events | timechart span=30s count()",
    "source=events | timechart span=500ms count()",
    "source=events | timechart span=1 count()",
    "source=events | timechart span=1h count() by b",
    "source=events | timechart span=1h limit=0 count() by k",
    "source=events | timechart span=1h max(p) | head 2",
    "source=events | timechart span=1h per_second(p) by k",
    "source=events | timechart span=1h limit=1 per_second(p) by k",
    "source=events | timechart per_hour(n) span=1d",
];

/// Commands that take lists apart, and that make them.
const LISTS: &[&str] = &[
    "source=objects | fields k | mvcombine k | nomv k",
    "source=objects | fields k | mvcombine k | mvexpand k | head 2",
    "source=objects | mvexpand l | fields id, l",
    "source=objects | expand l | fields id, l, l.y | head 1",
    "source=objects | fields id, l | expand l | fields id, l.y | head 1",
    "source=objects | expand l as l | fields id | head 1",
    "source=objects | mvexpand l.x | fields id",
    "source=objects | fields id, l | expand l",
    "source=objects | fields id, l | expand l as z",
    "source=objects | expand l | fields id, l.x",
    "source=objects | expand l as z | fields id, z",
    "source=objects | fields id, l | mvexpand l",
    "source=objects | fields id, l | mvexpand l limit=1",
    "source=objects | fields id, k | mvexpand k",
    "source=objects | where id < 3 | rex field=t '(?<c>[a-z])' max_match=3 | fields id, c | expand c",
    "source=objects | where id < 3 | rex field=t '(?<c>[a-z])' max_match=3 | fields id, c | mvexpand c limit=2",
    "source=objects | where id < 3 | rex field=t '(?<c>[a-z])' max_match=3 | fields id, c | nomv c",
    "source=objects | stats list(k) as l | expand l",
    "source=objects | stats values(k) as l | mvexpand l",
    "source=objects | fields k, h | mvcombine k",
    "source=objects | fields k, h | mvcombine k delim='-'",
    "source=objects | fields id | mvcombine id",
    "source=objects | expand l | sort id | head 3 | fields id, k",
];

/// Fields with several values, in PPL.
const VALUES_PPL: &[&str] = &[
    "source=lists | fields o, o.a, o.k",
    "source=lists | fields v, k, d",
    "source=lists | fields v | mvexpand v",
    "source=lists | expand l | expand l.m | fields l.m",
    "source=lists | fields l.m | expand l.m",
    "source=lists | eval z = v | fields z",
    "source=lists | sort v | fields v",
    "source=lists | head 9 | sort v | fields v",
    "source=lists | stats count() by v",
    "source=lists | where v = 4 | fields v",
    "source=lists | head 9 | where k = 's' | fields k",
    "source=lists | trendline sma(1, v) | fields v",
    "source=lists | regex k='r' | fields k",
    "source=lists | top v",
];

/// Fields with several values, in SQL.
const VALUES_SQL: &[&str] = &[
    "select o.a from lists where o.a = 2",
    "select k, count(*) from lists group by k",
    "select v from lists order by v",
    "select distinct v from lists",
    "select max(v), sum(v), count(v) from lists",
    "select k from lists where k = 's'",
    "select v from lists where upper(k) = 'R'",
    "select d from lists",
];

/// What is refused, with the whole error.
const REFUSED: &[&str] = &[
    "source=events | sort id | streamstats window=-1 sum(n) as s | fields id, s",
    "source=events | sort id | streamstats first(k), last(k) | fields id, `first(k)`, `last(k)`",
    "source=events | sort id | streamstats list(k) | fields id, `list(k)`",
    "source=events | sort id | streamstats percentile(n, 50) | fields id",
    "source=events | streamstats sum(zz)",
    "source=events | sort id | streamstats reset_before=zz=1 count() as s | fields id, s",
    "source=events | fields id, k | streamstats latest(k)",
    "source=events | bin n bins=1 | fields id, n",
    "source=events | bin n bins=50001 | fields id, n",
    "source=events | bin @timestamp span=1w | fields id, `@timestamp`",
    "source=events | bin @timestamp span=1q | fields id, `@timestamp`",
    "source=events | bin @timestamp span=1y | fields id, `@timestamp`",
    "source=events | bin @timestamp minspan=1h | fields id, `@timestamp`",
    "source=events | bin b span=10 | fields id, b",
    "source=events | bin n span=10 span=5 | fields id, n",
    "source=events | bin n bins=0",
    "source=events | bin zz",
    "source=events | chart count() over h by o",
    "source=events | chart count() over zz",
    "source=events | timechart timefield=zz count()",
    "source=events | fields id, k | timechart count()",
    "source=events | timechart count() by zz",
    "source=events | stats per_second(n)",
    "source=events | chart per_second(n) by h",
    "source=events | stats latest(k, zz)",
    "source=events | fields id, k | stats latest(k)",
    "source=events | bin b",
    "source=events | bin o",
    "source=events | bin @timestamp span=log10",
    "source=events | bin @timestamp span=1.5h | fields id, `@timestamp`",
    "source=events | bin n span=log1",
    "source=events | bin n span=0log10",
    "source=events | bin n span=2.5h | fields id, n",
    "source=events | bin @timestamp span=1000ms | fields id, `@timestamp`",
    "source=events | bin @timestamp span=7m aligntime='@d+xm' | fields id, `@timestamp`",
    "source=events | bin n bins=3 bins=4 | fields id, n",
    "source=events | bin zz span=3",
    "source=events | stats count() by span(`@timestamp`, 1h) | bin c span=3",
];

/// Lists that are refused, with the whole error.
const REFUSED_LISTS: &[&str] = &[
    "source=objects | mvcombine l | fields id",
    "source=objects | fields k, l | head 2 | mvcombine l",
    "source=objects | mvcombine zz",
    "source=objects | fields id, k | where id < 3 | mvcombine nosuch delim='x'",
    "source=objects | expand zz",
    "source=objects | fields id, l | mvexpand l limit=0",
    "source=objects | mvexpand zz",
    "source=objects | fields k, h | nomv k",
];

/// Eight events with times, numbers and names, each field missing somewhere, in one shard so that they keep their order.
fn events() -> Vec<Value> {
    let times = [
        "2024-01-01T10:00:00Z",
        "2024-01-01T10:00:40Z",
        "2024-01-01T10:01:10Z",
        "2024-01-01T10:03:00Z",
        "2024-01-01T10:03:59Z",
        "2024-01-01T11:00:00Z",
        "2024-01-02T10:00:00Z",
    ];
    let mut docs = vec![
        json!({"k": "a", "h": "u", "n": 10, "p": 1.5, "b": true}),
        json!({"k": "b", "h": "u", "n": 20, "p": 2.5, "b": false}),
        json!({"k": "a", "h": "v", "n": 35, "b": true}),
        json!({"k": "c", "h": "v", "n": 40, "p": 9.25}),
        json!({"h": "u", "n": 55, "p": -3.5, "b": true}),
        json!({"k": "a", "h": "u", "p": 120.0, "b": false}),
        json!({"k": "b", "h": "v", "n": -7, "p": 33.0, "b": true}),
        json!({"k": "b", "n": 100, "p": 0.5, "b": false}),
    ];
    for (doc, id) in docs.iter_mut().zip(1..) {
        doc["id"] = id.into();
        doc["t"] = format!("text {id}").into();
        doc["o"] = json!({"a": id * 2});
    }
    for (doc, time) in docs.iter_mut().zip(times) {
        doc["@timestamp"] = time.into();
    }
    docs
}

/// The events, two of them with a list of `nested` objects.
fn objects() -> Vec<Value> {
    let mut docs = events();
    docs[0]["l"] = json!([{"x": 0, "y": "y0"}, {"x": 1, "y": "y1"}]);
    docs[1]["l"] = json!([{"x": 0, "y": "y0"}, {"x": 1, "y": "y1"}, {"x": 2, "y": "y2"}]);
    docs
}

/// Four documents with several values, one or none in each field.
fn lists() -> Vec<Value> {
    vec![
        json!({"l": {"x": 1, "m": [{"y": "a"}, {"y": "b"}]}, "o": [{"a": 1, "k": "p"}, {"a": 2}], "v": [3, 4],
               "k": ["r", "s"], "d": ["2024-01-01", "2024-01-02"]}),
        json!({"l": [{"x": [5, 6]}, {"x": 7}], "o": {"a": 9}, "v": 5, "k": "z"}),
        json!({"l": [], "o": [], "v": [], "k": []}),
        json!({"l": [{"m": {"y": "q"}}, {"x": 7}], "o": [{"k": "n"}, {"a": 3}]}),
    ]
}

/// The mapping of the index `name`.
fn mapping(name: &str) -> Value {
    let number = json!({"type": "integer"});
    let word = json!({"type": "keyword"});
    let mut fields = json!({
        "id": number, "@timestamp": {"type": "date"}, "k": word, "h": word, "n": number, "p": {"type": "double"},
        "b": {"type": "boolean"}, "t": {"type": "text"}, "o": {"properties": {"a": number}},
    });
    if name == "objects" {
        fields["l"] = json!({"type": "nested", "properties": {"x": number, "y": word}});
    }
    if name == "lists" {
        let inner = json!({"type": "nested", "properties": {"y": word}});
        fields = json!({
            "l": {"type": "nested", "properties": {"x": number, "m": inner}},
            "o": {"properties": {"a": number, "k": word}}, "v": number, "k": word, "d": {"type": "date"},
        });
    }
    json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": fields}})
}

#[rstest]
#[case::stream("ppl_counts_rows_so_far", "events", STREAM)]
#[case::bin("ppl_puts_values_into_ranges", "events", BIN)]
#[case::chart("ppl_charts_groups", "events", CHART)]
#[case::timechart("ppl_charts_times", "events", TIMECHART)]
#[case::lists("ppl_takes_lists_apart", "objects", LISTS)]
#[case::values("several_values_in_ppl", "lists", VALUES_PPL)]
#[case::values_in_sql("several_values_in_sql", "lists", VALUES_SQL)]
#[case::refused("ppl_refuses_charts", "events", REFUSED)]
#[case::refused_lists("ppl_refuses_lists", "objects", REFUSED_LISTS)]
#[tokio::test]
async fn charts_and_lists(#[case] name: &str, #[case] kept: &str, #[case] queries: &[&str]) {
    let index = unique_name(&format!("ppl-{kept}"));
    let docs = match kept {
        "events" => events(),
        "objects" => objects(),
        _ => lists(),
    };
    put_docs(&index, &mapping(kept), &docs).await;
    let mut answers = Vec::new();
    for query in queries {
        let asked = query.replacen(kept, &index, 1);
        let answer = if query.starts_with("select") {
            sql("", &asked).await
        } else {
            ppl(&asked).await
        };
        answers.push(format!(
            "{query}\n    {}\n    {}",
            names(&answer.1),
            line(&answer)
        ));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(name, answers.join("\n").replace(&index, kept));
}
