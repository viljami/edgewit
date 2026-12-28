//! The slow logs of an index: what the server writes for its searches and writes, whatever `log.level` is. The log is
//! the process's, so this file runs alone in its own.

mod common;

use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
};

use common::{AppServer, server};
use edgewit::{config::Level, logging};
use serde_json::json;

/// What was logged.
#[derive(Debug, Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// The lines since the last call, from their level on, with `_` for each time and for the index's uuid.
    fn lines(&self, uuid: &str) -> Vec<String> {
        let bytes = std::mem::take(&mut *self.0.lock().unwrap());
        let text = String::from_utf8(bytes).unwrap().replace(uuid, "_");
        text.lines()
            .map(|line| {
                let line = line.split_once("Z ").unwrap().1.trim_start();
                let (before, rest) = line.split_once("took[").unwrap();
                let (_, rest) = rest.split_once("], took_millis[").unwrap();
                let (_, after) = rest.split_once("], ").unwrap();
                let Some((start, end)) = after.split_once("query=") else {
                    return format!("{before}{after}");
                };
                let end = end.trim_start_matches(|c: char| c.is_ascii_digit());
                format!("{before}{start}query=_{end}")
            })
            .collect()
    }
}

#[tokio::test]
async fn slow_searches_and_writes_are_logged() {
    let log = Log::default();
    let writer = log.clone();
    logging::init_to(Level::Error, move || writer.clone());
    let server = server();
    let slow = json!({"settings": {
        "index.search.slowlog.threshold": {"query.info": "0", "fetch.debug": "0"},
        "index.indexing.slowlog": {"threshold.index.warn": "0", "source": 13},
    }});
    server.put("/logs").json(&slow).await.assert_status_ok();
    let shown = server.get("/logs").await.json::<serde_json::Value>();
    let uuid = shown["logs"]["settings"]["index"]["uuid"].as_str().unwrap();

    let bulk = "{\"index\": {\"_id\": \"a\\nb\", \"routing\": \"r\"}}\n{ \"t\" : \"one two\" }\n\
                {\"index\": {\"_id\": \"2\"}}\n{\"t\": 2}\n{\"delete\": {\"_id\": \"2\"}}\n";
    server
        .post("/logs/_bulk?refresh=true")
        .content_type("application/x-ndjson")
        .bytes(bulk.into())
        .await
        .assert_status_ok();
    assert_eq!(
        log.lines(uuid),
        [
            r#"WARN index.indexing.slowlog.index: [logs/_] id[a\nb], routing[r], source[{"t":"one two]"#,
            r#"WARN index.indexing.slowlog.index: [logs/_] id[2], routing[], source[{"t":2}]"#,
        ]
    );

    server
        .post("/logs/_search")
        .add_header("x-opaque-id", "me")
        .json(&json!({"query": {"match": {"t": "one"}}, "stats": ["g"]}))
        .await
        .assert_status_ok();
    let said = "[logs][0] total_hits[1 hits], stats[g], search_type[QUERY_THEN_FETCH], total_shards[1], \
                source[{\"query\":{\"match\":{\"t\":\"one\"}},\"stats\":[\"g\"]}], id[me]";
    assert_eq!(
        log.lines(uuid),
        [
            format!("INFO index.search.slowlog.query: {said}"),
            format!("DEBUG index.search.slowlog.fetch: {said}"),
        ]
    );

    server
        .put("/logs/_settings")
        .json(&json!({"index.search.slowlog.level": "WARN", "index.indexing.slowlog.threshold.index.warn": null}))
        .await
        .assert_status_ok();
    server.post("/logs/_search").await.assert_status_ok();
    server
        .put("/logs/_doc/3")
        .json(&json!({"t": "x"}))
        .await
        .assert_status_success();
    assert_eq!(log.lines(uuid), [""; 0]);

    a_search_is_logged_as_a_whole(&server, &log).await;
}

/// The cluster's own slow log has a line for each request, however many shards it searched.
async fn a_search_is_logged_as_a_whole(server: &AppServer, log: &Log) {
    let set = async |settings| {
        let body = json!({ "transient": settings });
        let answer = server.put("/_cluster/settings").json(&body).await;
        answer.assert_status_ok();
    };
    let slow = "cluster.search.request.slowlog";
    set(json!({format!("{slow}.level"): "info", format!("{slow}.threshold"): {"info": "0", "trace": "0"}})).await;
    let wide = json!({"settings": {"number_of_shards": 2}});
    server.put("/wide").json(&wide).await.assert_status_ok();
    server
        .post("/logs,wide/_search")
        .add_header("x-opaque-id", "me")
        .json(&json!({"size": 0}))
        .await
        .assert_status_ok();
    server.get("/wide/_count").await.assert_status_ok();
    server
        .get("/missing/_search")
        .await
        .assert_status_not_found();
    let start =
        "INFO cluster.search.request.slowlog: phase_took_millis[{expand=0, query=_, fetch=0}]";
    let shards = |all| format!("shards[{{total:{all}, successful:{all}, skipped:0, failed:0}}]");
    assert_eq!(
        log.lines("-"),
        [
            format!(
                "{start}, total_hits[1 hits], search_type[QUERY_THEN_FETCH], {}, indices[logs, wide], \
                 source[{{\"size\":0}}], id[me]request_id[]",
                shards(3)
            ),
            format!(
                "{start}, total_hits[0 hits], search_type[QUERY_THEN_FETCH], {}, indices[wide], \
                 source[{{\"size\":0,\"track_total_hits\":2147483647}}], id[], request_id[]",
                shards(2)
            ),
        ]
    );
    set(json!({format!("{slow}.level"): "WARN"})).await;
    server.get("/wide/_search").await.assert_status_ok();
    assert_eq!(log.lines("-"), [""; 0]);
}
