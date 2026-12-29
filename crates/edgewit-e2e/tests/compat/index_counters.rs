//! What each kind of request adds to the counters of `_stats`, and how `_stats` shows them: its levels, the fields that
//! it is asked for, and the columns of `_cat/indices`, `_cat/shards` and `_cat/nodes` that show the same counters.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/stats/>

use std::collections::BTreeMap;

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, created, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// The counters that a request adds the same to, whatever is behind them.
const COUNTED: &[&str] = &[
    "indexing.index_total",
    "indexing.index_failed",
    "indexing.delete_total",
    "indexing.noop_update_total",
    "get.total",
    "get.exists_total",
    "get.missing_total",
    "search.open_contexts",
    "search.query_total",
    "search.fetch_total",
    "search.scroll_total",
    "search.scroll_current",
    "search.point_in_time_total",
    "search.point_in_time_current",
    "search.suggest_total",
    "merges.total",
    "translog.operations",
];

fn at<'a>(value: &'a Value, place: &str) -> &'a Value {
    place.split('.').fold(value, |at, part| &at[part])
}

/// One shard that refreshes only when it is told to.
async fn index() -> String {
    let name = unique_name("counted");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0, "refresh_interval": "-1"},
        "mappings": {"properties": {
            "s": {"type": "completion"},
            "k": {"type": "keyword"},
            "t": {"type": "text", "fielddata": true},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), 200);
    name
}

async fn counters(index: &str) -> BTreeMap<&'static str, i64> {
    let answer = ok("GET", &format!("/{index}/_stats"), None).await;
    let total = &answer["_all"]["total"];
    let counted = COUNTED.iter();
    counted
        .map(|place| (*place, at(total, place).as_i64().expect(place)))
        .collect()
}

/// Sends a request and lists what it added to which counter.
async fn adds(index: &str, method: &str, path: &str, body: Option<&str>) -> (Value, Value) {
    let before = counters(index).await;
    let path = path.replace("INDEX", index);
    let body = body.map(|body| body.replace("INDEX", index));
    let (_, answer) = call(method, &path, body.as_deref()).await;
    let added: serde_json::Map<String, Value> = counters(index)
        .await
        .into_iter()
        .filter(|(place, now)| before[place] != *now)
        .map(|(place, now)| (place.to_owned(), json!(now - before[place])))
        .collect();
    (answer, Value::Object(added))
}

const DOC: &str = r#"{"s":"ab","t":"x y","k":"v"}"#;

#[tokio::test]
async fn writes_and_reads_are_counted() {
    let name = index().await;
    let bulk = [5, 6, 7, 8]
        .map(|id| format!("{{\"index\":{{\"_id\":\"{id}\"}}}}\n{{\"k\":\"a\"}}\n"))
        .concat()
        + "{\"delete\":{\"_id\":\"8\"}}\n";
    let mut added = Vec::new();
    for (what, method, path, body) in [
        ("a document", "PUT", "/INDEX/_doc/1", Some(DOC)),
        ("the same again", "PUT", "/INDEX/_doc/1", Some(DOC)),
        ("one that is there", "PUT", "/INDEX/_create/1", Some(DOC)),
        (
            "one that does not fit",
            "PUT",
            "/INDEX/_doc/9",
            Some(r#"{"k":{"a":1}}"#),
        ),
        (
            "a change",
            "POST",
            "/INDEX/_update/1",
            Some(r#"{"doc":{"n":1}}"#),
        ),
        (
            "no change",
            "POST",
            "/INDEX/_update/1",
            Some(r#"{"doc":{"n":1}}"#),
        ),
        ("a read", "GET", "/INDEX/_doc/1", None),
        ("a read of nothing", "GET", "/INDEX/_doc/77", None),
        ("its source", "GET", "/INDEX/_source/1", None),
        (
            "several",
            "POST",
            "/INDEX/_mget",
            Some(r#"{"ids":["1","2","3"]}"#),
        ),
        ("nothing to delete", "DELETE", "/INDEX/_doc/55", None),
        ("a bulk request", "POST", "/INDEX/_bulk", Some(&bulk)),
        ("a flush", "POST", "/INDEX/_flush", None),
        ("one document more", "PUT", "/INDEX/_doc/20", Some(DOC)),
        (
            "one segment",
            "POST",
            "/INDEX/_forcemerge?max_num_segments=1",
            None,
        ),
    ] {
        added.push(json!({what: adds(&name, method, path, body).await.1}));
    }
    assert_json_snapshot!("writes_and_reads_are_counted", added);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn searches_are_counted() {
    let name = index().await;
    created("PUT", &format!("/{name}/_doc/1"), DOC).await;
    created("PUT", &format!("/{name}/_doc/2?refresh=true"), DOC).await;
    let mut added = Vec::new();
    for (what, path, body) in [
        ("a search", "/INDEX/_search", "{}"),
        (
            "without hits",
            "/INDEX/_search",
            r#"{"size":0,"aggs":{"k":{"terms":{"field":"k"}}}}"#,
        ),
        (
            "nothing found",
            "/INDEX/_search",
            r#"{"query":{"term":{"k":"none"}}}"#,
        ),
        ("a count", "/INDEX/_count", "{}"),
        (
            "a suggestion",
            "/INDEX/_search",
            r#"{"query":{"match_all":{}},"suggest":{"a":{"prefix":"a","completion":{"field":"s"}}}}"#,
        ),
        (
            "a suggestion alone",
            "/INDEX/_search",
            r#"{"suggest":{"a":{"prefix":"a","completion":{"field":"s"}}}}"#,
        ),
        (
            "two at once",
            "/INDEX/_msearch",
            "{}\n{}\n{}\n{\"size\":0}\n",
        ),
    ] {
        added.push(json!({what: adds(&name, "POST", path, Some(body)).await.1}));
    }
    let (page, scroll) = adds(
        &name,
        "POST",
        "/INDEX/_search?scroll=1m",
        Some(r#"{"size":1}"#),
    )
    .await;
    let id = json!({"scroll_id": page["_scroll_id"]}).to_string();
    let renewed = json!({"scroll_id": page["_scroll_id"], "scroll": "1m"}).to_string();
    let next = adds(&name, "POST", "/_search/scroll", Some(&renewed))
        .await
        .1;
    let free = adds(&name, "DELETE", "/_search/scroll", Some(&id)).await.1;
    added.push(json!({"a scroll": scroll, "its next page": next, "its end": free}));
    let (pit, open) = adds(
        &name,
        "POST",
        "/INDEX/_search/point_in_time?keep_alive=1m",
        None,
    )
    .await;
    let search = json!({"pit": {"id": pit["pit_id"]}}).to_string();
    let read = adds(&name, "POST", "/_search", Some(&search)).await.1;
    let id = json!({"pit_id": [pit["pit_id"]]}).to_string();
    let free = adds(&name, "DELETE", "/_search/point_in_time", Some(&id))
        .await
        .1;
    added.push(json!({"a point in time": open, "a search in it": read, "its end": free}));
    assert_json_snapshot!("searches_are_counted", added);
    delete_index_quietly(&name).await;
}

/// The names in `value`, and in the objects below it.
fn names(value: &Value) -> Value {
    match value {
        Value::Object(fields) => fields
            .iter()
            .map(|(name, value)| (name.clone(), names(value)))
            .collect(),
        _ => Value::Null,
    }
}

#[tokio::test]
async fn an_index_has_every_metric() {
    let name = index().await;
    let answer = ok("GET", &format!("/{name}/_stats"), None).await;
    let index = &answer["indices"][&name]["total"];
    assert_json_snapshot!("an_index_has_every_metric", names(index));
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn the_level_says_how_deep_the_answer_goes() {
    let name = index().await;
    let stats = |level: &str| format!("/{name}/_stats/docs?level={level}");
    let whole = ok("GET", &stats("cluster"), None).await;
    assert_eq!(whole.get("indices"), None);
    assert_eq!(whole["_all"]["total"]["docs"]["count"], 0);
    let shards = ok("GET", &stats("shards"), None).await;
    let shard = &shards["indices"][&name]["shards"]["0"][0];
    assert_eq!(shard["docs"], json!({"count": 0, "deleted": 0}));
    assert_eq!(shard["routing"]["state"], "STARTED");
    assert_eq!(shard["routing"]["primary"], true);
    let nothing = json!({"max_seq_no": -1, "local_checkpoint": -1, "global_checkpoint": -1});
    assert_eq!(shard["seq_no"], nothing);
    assert_eq!(shard["shard_path"]["is_custom_data_path"], false);
    delete_index_quietly(&name).await;
}

#[rstest]
#[case::level(
    "docs?level=all",
    "level parameter must be one of [cluster] or [indices] or [shards] but was [all]"
)]
#[case::all_and_one(
    "docs,_all",
    "request [/_stats/docs,_all] contains _all and individual metrics [docs,_all]"
)]
#[case::unknown(
    "suggest",
    "request [/_stats/suggest] contains unrecognized metric: [suggest]"
)]
#[tokio::test]
async fn what_stats_refuses(#[case] rest: &str, #[case] reason: &str) {
    let refused = refused("GET", &format!("/_stats/{rest}"), None).await;
    let expected = (
        400,
        "illegal_argument_exception".to_owned(),
        reason.to_owned(),
    );
    assert_eq!(refused, expected);
}

#[tokio::test]
async fn fields_are_shown_when_they_are_asked_for() {
    let name = index().await;
    created("PUT", &format!("/{name}/_doc/1?refresh=true"), DOC).await;
    let sort = r#"{"aggs":{"t":{"terms":{"field":"t"}}}}"#;
    ok("POST", &format!("/{name}/_search"), Some(sort)).await;
    for (asked, completion) in [
        ("fields=*", vec!["s"]),
        ("fields=t", vec![]),
        ("fielddata_fields=t&completion_fields=k,s*", vec!["s"]),
    ] {
        let path = format!("/{name}/_stats/completion,fielddata?{asked}");
        let answer = ok("GET", &path, None).await;
        let total = &answer["_all"]["total"];
        let of = |metric: &str| -> Vec<String> {
            let fields = total[metric]["fields"].as_object().expect(asked);
            fields.keys().cloned().collect()
        };
        assert_eq!(of("completion"), completion, "{asked}");
        assert_eq!(of("fielddata"), ["t"], "{asked}");
    }
    let plain = ok("GET", &format!("/{name}/_stats/completion"), None).await;
    assert_eq!(plain["_all"]["total"]["completion"].get("fields"), None);
    delete_index_quietly(&name).await;
}

/// Every column with its names and what it shows.
#[rstest]
#[case::indices("indices")]
#[case::shards("shards")]
#[case::nodes("nodes")]
#[tokio::test]
async fn cat_has_a_column_for_each_counter(#[case] api: &str) {
    let response = crate::response::get(&format!("/_cat/{api}?help")).await;
    let help = response.text().await.unwrap();
    let columns: Vec<Vec<&str>> = help
        .lines()
        .map(|line| line.splitn(3, '|').map(str::trim).collect())
        .collect();
    let mut settings = insta::Settings::clone_current();
    settings.set_snapshot_suffix(api);
    settings.bind(|| assert_json_snapshot!("cat_has_a_column_for_each_counter", columns));
}

#[tokio::test]
async fn cat_shows_the_counters_of_an_index_and_of_its_shards() {
    let name = index().await;
    created("PUT", &format!("/{name}/_doc/1?refresh=true"), DOC).await;
    ok("GET", &format!("/{name}/_doc/1"), None).await;
    ok("POST", &format!("/{name}/_search"), Some("{}")).await;
    let shared = "indexing.index_total,get.total,get.missing_total,search.query_total,search.fetch_total,\
                  search.scroll_current,segments.count,merges.total,suggest.total";
    let own =
        "pri.indexing.index_total,pri.get.exists_total,search.throttled,system,system.description";
    let path = format!("/_cat/indices/{name}?format=json&h={shared},{own}");
    let index = ok("GET", &path, None).await;
    let shared = shared.trim_end_matches(",suggest.total");
    let path = format!(
        "/_cat/shards/{name}?format=json&h={shared},seq_no.max,docs.deleted,unassigned.reason"
    );
    let shards = ok("GET", &path, None).await;
    let system = ok(
        "GET",
        &format!("/_cat/indices/{name}?format=json&system=false"),
        None,
    )
    .await;
    let shown = names(&system[0]);
    let none = ok(
        "GET",
        &format!("/_cat/indices/{name}?format=json&system=true"),
        None,
    )
    .await;
    let all =
        json!({"index": index, "shards": shards, "with system": shown, "of the system": none});
    assert_json_snapshot!("cat_shows_the_counters_of_an_index_and_of_its_shards", all);
    let path = format!("/_cat/indices/{name}?format=json&h=last_index_request_timestamp_string");
    let when = ok("GET", &path, None).await;
    let when = when[0]["last_index_request_timestamp_string"]
        .as_str()
        .unwrap_or_default();
    assert!(when.ends_with('Z') && when.contains('T'), "{when}");
    delete_index_quietly(&name).await;
}

/// The figures of the machine are never the same, so only their form is.
#[tokio::test]
async fn cat_shows_the_machine_of_a_node() {
    let path = "/_cat/nodes?format=json&bytes=b&h=pid,port,version,disk.total,disk.used_percent,heap.percent,heap.max,\
                ram.max,ram.percent,file_desc.current,file_desc.percent,cpu,load_1m,indexing.index_total,get.total";
    let nodes = ok("GET", path, None).await;
    let node = nodes[0].as_object().expect("a node");
    assert_eq!(node["version"], "3.10.1");
    for (column, value) in node.iter().filter(|(column, _)| *column != "version") {
        let shown = value.as_str().expect(column);
        assert!(shown.parse::<f64>().is_ok(), "{column}: {shown}");
    }
}
