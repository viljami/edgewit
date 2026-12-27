//! Data streams, as OpenSearch 3.10.1 answers them: the template, the first write, what a stream refuses, and what
//! reaches its backing indices.
//! <https://docs.opensearch.org/3.10/im-plugin/data-streams/>
//!
//! Each case is a list of requests on streams of its own; the snapshot is OpenSearch's answer to each, whole apart
//! from uuids, dates, sizes and durations. In the requests `ID` is the test's own id, `$S` its first stream and `$B`
//! that stream's backing index.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{changing_cluster, unique_name},
};

const TEMPLATE: &str = r#"{"index_patterns":["ID-*"],"data_stream":{},"priority":500,"template":{"settings":{"number_of_replicas":0},"mappings":{"properties":{"n":{"type":"long"}}}}}"#;

/// Removes the `caused_by` of a body or document that could not be parsed, which Edgewit leaves out (ADR 0006).
fn without_parser_messages(answer: &mut Value) {
    let Some(error) = answer.get_mut("error").and_then(Value::as_object_mut) else {
        return;
    };
    let reason = error["reason"].as_str().unwrap_or_default();
    if reason.starts_with("failed to parse field [") || reason.contains("] failed to parse field [")
    {
        error.remove("caused_by");
    }
}

/// The requests of one test and the answers to them.
struct Recorder {
    id: String,
    steps: Vec<String>,
}

impl Recorder {
    fn new() -> Self {
        Self {
            id: unique_name("stream"),
            steps: Vec::new(),
        }
    }

    fn named(&self, text: &str) -> String {
        text.replace("$B", ".ds-ID-a-000001")
            .replace("$S", "ID-a")
            .replace("ID", &self.id)
    }

    /// Sends `line`, a method, a path and maybe a body, and records the answer.
    async fn send(&mut self, line: &str) {
        let mut parts = line.splitn(3, ' ');
        let method = parts.next().unwrap_or_default();
        let path = self.named(parts.next().unwrap_or_default());
        let body = parts
            .next()
            .map(|body| self.named(body).replace("\\n", "\n"));
        let (status, mut answer) = {
            let _changing = changing_cluster().await;
            call(method, &path, body.as_deref()).await
        };
        redact(&mut answer);
        without_parser_messages(&mut answer);
        let answer = match &answer {
            Value::String(text) => text.clone(),
            answer => answer.to_string(),
        };
        self.steps.push(format!(
            "{line}\n  {} {}",
            status.as_u16(),
            answer.replace(&self.id, "ID").trim_end()
        ));
    }

    async fn finish(self) -> String {
        let _changing = changing_cluster().await;
        for path in [
            "/_data_stream/ID*",
            "/ID*,old-ID*,.ds-ID*?expand_wildcards=all",
            "/_index_template/ID*",
        ] {
            let _ = call("DELETE", &self.named(path), None).await;
        }
        self.steps.join("\n")
    }
}

/// Replaces what differs between two runs or two servers.
fn redact(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for (key, value) in object.iter_mut() {
                match key.as_str() {
                    "index_uuid" | "uuid" if value != "_na_" => *value = json!("[uuid]"),
                    "created" if value.is_string() => *value = json!("[created]"),
                    "took"
                    | "creation_date"
                    | "store_size_bytes"
                    | "total_store_size_bytes"
                    | "store_size"
                    | "total_store_size"
                        if !value.is_object() =>
                    {
                        *value = json!(format!("[{key}]"));
                    }
                    "reason" => {
                        if let Some(text) = value.as_str() {
                            *value = json!(without_uuid(text));
                        }
                    }
                    _ => redact(value),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact),
        _ => {}
    }
}

/// `text` with the uuid of each `[index/uuid]` replaced.
fn without_uuid(text: &str) -> String {
    text.split(']')
        .map(|part| match part.rsplit_once('/') {
            Some((before, uuid)) if uuid.len() == 22 => format!("{before}/uuid"),
            _ => part.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("]")
}

/// Creates the template and the stream `$S` with two documents, then records the answers to `requests`.
async fn record(requests: &[&str]) -> String {
    let mut recorder = Recorder::new();
    let template = format!("PUT /_index_template/ID-t {TEMPLATE}");
    for line in [
        template.as_str(),
        r#"PUT /$S/_create/1 {"@timestamp":"2026-01-01T00:00:00Z","n":1}"#,
        r#"PUT /$S/_create/2?refresh=true {"@timestamp":"2026-01-02T00:00:00Z","n":2}"#,
    ] {
        recorder.send(line).await;
    }
    recorder.steps.clear();
    for line in requests {
        recorder.send(line).await;
    }
    recorder.finish().await
}

/// The template and the first write create the stream.
#[tokio::test]
async fn a_write_creates_the_stream_its_template_describes() {
    let mut recorder = Recorder::new();
    let template = format!("PUT /_index_template/ID-t {TEMPLATE}");
    for line in [
        template.as_str(),
        "GET /_index_template/ID-t",
        "GET /_data_stream/$S",
        "GET /_data_stream/ID-*",
        r#"PUT /$S/_create/1 {"@timestamp":"2026-01-01T00:00:00Z","n":1}"#,
        "GET /_data_stream/$S",
        "GET /$S",
        "GET /$S/_mapping",
        "GET /$S/_settings",
        "PUT /_data_stream/$S",
        "PUT /_data_stream/ID-b",
        "GET /_data_stream/ID-*",
        "GET /_data_stream/$S,ID-b",
        "GET /_data_stream/$S,ID-none",
        "GET /_data_stream/$B",
        r#"POST /_bulk?refresh=true {"create":{"_index":"ID-c","_id":"1"}}\n{"@timestamp":1}\n{"index":{"_index":"ID-d","_id":"1"}}\n{"@timestamp":1}\n"#,
        "GET /_data_stream/ID-c",
        "GET /_data_stream/ID-d",
    ] {
        recorder.send(line).await;
    }
    insta::assert_snapshot!(recorder.finish().await);
}

/// What the streams' own API answers.
#[rstest]
#[case("api_names", &[
    "PUT /_data_stream/other-ID",
    "PUT /_data_stream/ID-B",
    "PUT /_data_stream/.ID-b",
    "PUT /_data_stream/_ID-b",
    "PUT /_data_stream/ID-%23",
    "PUT /_data_stream/ID-b%2Cc",
    "PUT /ID-b {}",
    "PUT /$S {}",
])]
#[case("api_duplicates", &[
    "PUT /other-ID {}",
    "PUT /other-ID/_alias/$S",
    "PUT /other-ID/_alias/ID-w",
    "PUT /_data_stream/ID-w",
    "PUT /.ds-ID-q-000001 {}",
    "PUT /_data_stream/ID-q",
    "DELETE /other-ID",
])]
#[case("api_delete", &[
    "DELETE /$S",
    "DELETE /ID-*",
    "DELETE /$B",
    "DELETE /.ds-ID-*",
    "DELETE /_data_stream/ID-none",
    "DELETE /_data_stream/ID-none*",
    "GET /_data_stream/ID-*",
    "DELETE /_data_stream/$S",
    "GET /$B",
    "GET /$S/_search",
    "GET /_data_stream/ID-*",
    "DELETE /_index_template/ID-t",
])]
#[case("api_stats", &[
    "GET /_data_stream/$S/_stats",
    "GET /_data_stream/ID-*/_stats?human=true",
    "GET /_data_stream/ID-none/_stats",
    "GET /_data_stream/ID-none*/_stats",
])]
#[case("api_later_names", &[
    r#"PUT /.ds-ID-a-000005 {"settings":{"number_of_replicas":0}}"#,
    r#"PUT /.ds-ID-a-7 {"settings":{"number_of_replicas":0}}"#,
    r#"PUT /ID_index {"aliases":{".ds-ID-a-000006":{}},"settings":{"number_of_replicas":0}}"#,
    r#"PUT /.ds-ID-a-x {"settings":{"number_of_replicas":0}}"#,
    r#"PUT /.ds-ID-c-000002 {"settings":{"number_of_replicas":0}}"#,
    "PUT /_data_stream/ID-c",
])]
#[case("api_requests", &[
    "GET /_data_stream/$S?foo=1",
    "PUT /_data_stream/ID-x?foo=1",
    "DELETE /_data_stream/$S?foo=1",
    "GET /_data_stream/$S/_stats?foo=1",
])]
#[tokio::test]
async fn the_data_stream_api_answers(#[case] name: &str, #[case] requests: &[&str]) {
    insta::assert_snapshot!(name, record(requests).await);
}

/// Templates and the streams that need them.
#[rstest]
#[case("template_in_use", &[
    "DELETE /_index_template/ID-t",
    r#"PUT /_index_template/ID-t {"index_patterns":["ID-*"],"priority":500}"#,
    r#"PUT /_index_template/ID-t {"index_patterns":["zz-ID-*"],"data_stream":{},"priority":500}"#,
    r#"PUT /_index_template/ID-t2 {"index_patterns":["ID-a*"],"priority":600}"#,
    r#"PUT /_index_template/ID-t2 {"index_patterns":["ID-a*"]}"#,
    r#"PUT /_index_template/ID-t3 {"index_patterns":["ID-a*"],"priority":601,"data_stream":{}}"#,
    "GET /_data_stream/$S",
    "DELETE /_index_template/ID-t",
    "GET /_index_template/ID-t",
])]
#[case("template_bodies", &[
    r#"PUT /_index_template/ID-u {"index_patterns":["refused*"],"data_stream":{"timestamp_field":{}},"priority":600}"#,
    r#"PUT /_index_template/ID-u {"index_patterns":["refused*"],"data_stream":{"timestamp_field":{"name":5}},"priority":600}"#,
    r#"PUT /_index_template/ID-u {"index_patterns":["refused*"],"data_stream":true,"priority":600}"#,
    r#"PUT /_index_template/ID-u {"index_patterns":["refused*"],"data_stream":null,"priority":600}"#,
    r#"PUT /_index_template/ID-u {"index_patterns":["ID-u*"],"data_stream":{"timestamp_field":{"name":"at"}},"priority":600,"template":{"settings":{"number_of_replicas":0}}}"#,
    "GET /_index_template/ID-u",
    r#"PUT /ID-u/_create/1 {"at":1}"#,
    r#"PUT /ID-u/_create/2 {"@timestamp":1}"#,
    "GET /_data_stream/ID-u",
    "GET /ID-u/_mapping",
])]
#[case("template_hidden", &[
    r#"PUT /_index_template/ID-u {"index_patterns":["ID-u*"],"data_stream":{"hidden":true},"priority":600,"template":{"settings":{"number_of_replicas":0}}}"#,
    "GET /_index_template/ID-u",
    r#"PUT /ID-u/_create/1 {"@timestamp":1}"#,
    "GET /_data_stream/ID-u",
])]
#[case("template_a_nested_timestamp", &[
    r#"PUT /_index_template/ID-u {"index_patterns":["ID-u*"],"data_stream":{"timestamp_field":{"name":"event.at"}},"priority":600,"template":{"settings":{"number_of_replicas":0}}}"#,
    r#"PUT /ID-u/_create/1 {"event":{"at":1}}"#,
    r#"PUT /ID-u/_create/2 {"event.at":1}"#,
    r#"PUT /ID-u/_create/3 {"event":{}}"#,
    "GET /ID-u/_mapping",
])]
#[case("template_a_timestamp_of_the_template", &[
    r#"PUT /_index_template/ID-u {"index_patterns":["ID-u*"],"data_stream":{},"priority":600,"template":{"settings":{"number_of_replicas":0,"index.hidden":false},"mappings":{"properties":{"@timestamp":{"type":"date","format":"epoch_second"}}}}}"#,
    r#"PUT /ID-u/_create/1 {"@timestamp":100}"#,
    r#"PUT /ID-u/_create/2 {"@timestamp":"2026-01-01"}"#,
    "GET /ID-u",
])]
#[tokio::test]
async fn templates_and_streams(#[case] name: &str, #[case] requests: &[&str]) {
    insta::assert_snapshot!(name, record(requests).await);
}

/// A stream takes new documents only, each with one timestamp.
#[rstest]
#[case("writes_to_the_stream", &[
    r#"PUT /$S/_doc/1 {"@timestamp":1}"#,
    r#"PUT /$S/_create/1 {"@timestamp":1}"#,
    r#"PUT /$S/_doc/3?op_type=create {"@timestamp":1}"#,
    r#"PUT /$S/_doc/3?op_type=foo {"@timestamp":1}"#,
    r#"POST /$S/_doc?op_type=index {"@timestamp":1}"#,
    r#"PUT /$S/_create/4?op_type=index {"@timestamp":1}"#,
    r#"PUT /$S/_create/4 {"n":1}"#,
    r#"PUT /$S/_create/4 {"@timestamp":[1,2]}"#,
    r#"PUT /$S/_create/4 {"@timestamp":[1]}"#,
    r#"PUT /$S/_create/5 {"@timestamp":null}"#,
    r#"PUT /$S/_create/5 {"@timestamp":"zz"}"#,
    r#"POST /$S/_update/1 {"doc":{"n":3}}"#,
    "DELETE /$S/_doc/1",
])]
#[case("writes_to_a_backing_index", &[
    r#"PUT /$B/_doc/77 {"@timestamp":5}"#,
    r#"POST /$B/_doc {"@timestamp":5}"#,
    r#"PUT /$B/_create/78 {"@timestamp":5}"#,
    r#"PUT /$B/_doc/77?if_seq_no=0&if_primary_term=1 {"@timestamp":5}"#,
    r#"PUT /$B/_doc/1?if_seq_no=0&if_primary_term=1 {"n":5}"#,
    r#"PUT /$B/_doc/1?if_seq_no=0&if_primary_term=1 {"@timestamp":5}"#,
    r#"POST /$B/_update/1 {"doc":{"n":3}}"#,
    r#"POST /$B/_update/1 {"doc":{"@timestamp":null}}"#,
    r#"POST /$B/_update/9 {"doc":{"n":3},"doc_as_upsert":true}"#,
    "DELETE /$B/_doc/1",
])]
#[case("writes_in_bulk", &[
    r#"POST /_bulk {"index":{"_index":"$S","_id":"9"}}\n{"@timestamp":1}\n{"create":{"_index":"$S","_id":"1"}}\n{"@timestamp":1}\n{"create":{"_index":"$S","_id":"7"}}\n{"n":1}\n{"update":{"_index":"$S","_id":"1"}}\n{"doc":{"n":1}}\n{"delete":{"_index":"$S","_id":"1"}}\n{"create":{"_index":"$S","_id":"8"}}\n{"@timestamp":1}\n"#,
    r#"POST /_bulk {"index":{"_index":"$B","_id":"9"}}\n{"@timestamp":1}\n{"create":{"_index":"$B","_id":"7"}}\n{"@timestamp":1}\n{"update":{"_index":"$B","_id":"1"}}\n{"doc":{"n":1}}\n{"delete":{"_index":"$B","_id":"1"}}\n"#,
    r#"POST /$S/_bulk {"create":{"_id":"20"}}\n{"@timestamp":1}\n{"index":{"_id":"21"}}\n{"@timestamp":1}\n"#,
])]
#[tokio::test]
async fn writes(#[case] name: &str, #[case] requests: &[&str]) {
    insta::assert_snapshot!(name, record(requests).await);
}

/// What reads a stream, its backing index or a wildcard.
#[rstest]
#[case("reads_searches", &[
    r#"POST /$S/_search {"sort":"@timestamp"}"#,
    r#"POST /ID-*/_search {"sort":"@timestamp"}"#,
    r#"POST /$B/_search {"sort":"@timestamp"}"#,
    r#"POST /.ds-ID-*/_search {"sort":"@timestamp"}"#,
    r#"POST /*ds-ID-*/_search {"sort":"@timestamp"}"#,
    "GET /ID-*/_count",
    "GET /$S/_count",
    r#"POST /_msearch {"index":"$S"}\n{"size":0}\n{"index":"$B"}\n{"size":0}\n"#,
    "GET /$S/_field_caps?fields=n,@timestamp",
    "GET /ID-*/_field_caps?fields=n",
])]
#[case("reads_one_document", &[
    "GET /$S/_doc/1",
    "HEAD /$S/_doc/1",
    "GET /$B/_doc/1",
    r#"POST /$S/_mget {"ids":["1"]}"#,
    r#"POST /$S/_explain/1 {"query":{"match_all":{}}}"#,
])]
#[case("reads_names", &[
    "HEAD /$S",
    "GET /_cat/indices/$S?h=index,docs.count,health",
    "GET /_cat/indices/ID-*?h=index",
    "GET /_cat/shards/$S?h=index,shard",
    "GET /_cat/count/$S?h=count",
    "GET /_resolve/index/$S",
    "GET /_resolve/index/ID-*",
    "GET /_resolve/index/*ds-ID-*",
    "GET /_resolve/index/.ds-ID-*",
    "GET /_resolve/index/$B",
    "GET /$S/_stats/docs",
])]
#[tokio::test]
async fn reads(#[case] name: &str, #[case] requests: &[&str]) {
    insta::assert_snapshot!(name, record(requests).await);
}

/// The index APIs on a stream and its backing index.
#[rstest]
#[case("index_apis_aliases", &[
    "PUT /$B/_alias/zz-ID",
    r#"POST /_aliases {"actions":[{"add":{"index":"$B","alias":"zz-ID"}}]}"#,
    "GET /$S/_alias",
    "GET /_alias/$S",
])]
#[case("index_apis_changes", &[
    r#"PUT /$S/_mapping {"properties":{"q":{"type":"long"}}}"#,
    r#"PUT /$S/_settings {"index":{"refresh_interval":"5s"}}"#,
    "GET /$S",
    "POST /$S/_close",
    "POST /$B/_close",
    "POST /$S/_open",
    "POST /$S/_refresh",
    "POST /$S/_flush",
    "POST /$S/_forcemerge",
])]
#[case("index_apis_by_query", &[
    r#"POST /$S/_update_by_query?refresh=true {"query":{"term":{"n":1}}}"#,
    r#"POST /$S/_delete_by_query?refresh=true {"query":{"term":{"n":2}}}"#,
    r#"POST /_reindex?refresh=true {"source":{"index":"$S"},"dest":{"index":"ID-b"}}"#,
    r#"POST /_reindex?refresh=true {"source":{"index":"$S"},"dest":{"index":"ID-b","op_type":"create"}}"#,
    "GET /ID-b/_search",
])]
#[tokio::test]
async fn index_apis(#[case] name: &str, #[case] requests: &[&str]) {
    insta::assert_snapshot!(name, record(requests).await);
}

/// A stream rolls over to its next backing index, which takes the writes.
#[rstest]
#[case("rollover_conditions", &[
    "POST /$S/_rollover?dry_run=true",
    r#"POST /$S/_rollover {"conditions":{"max_docs":5}}"#,
    r#"POST /$S/_rollover {"conditions":{"max_docs":5,"max_age":"1d","max_size":"1gb"}}"#,
    r#"POST /$S/_rollover?dry_run=true {"conditions":{"max_docs":1,"max_age":"1d"}}"#,
    "GET /_data_stream/$S",
    r#"POST /$S/_rollover {"conditions":{"max_docs":1,"max_age":"1d"}}"#,
    "GET /_data_stream/$S",
])]
#[case("rollover_refused", &[
    "POST /$S/_rollover/other",
    r#"POST /$S/_rollover {"settings":{"number_of_shards":2}}"#,
    r#"POST /$S/_rollover {"mappings":{"properties":{"z":{"type":"long"}}}}"#,
    r#"POST /$S/_rollover {"aliases":{"zz":{}}}"#,
    r#"POST /$S/_rollover {"settings":{},"aliases":{}}"#,
    "POST /$B/_rollover",
    "POST /ID-*/_rollover",
    "POST /ID-none/_rollover",
])]
#[case("rollover_generations", &[
    "POST /$S/_rollover",
    r#"PUT /$S/_create/1?refresh=true {"@timestamp":3}"#,
    r#"PUT /$B/_doc/1?if_seq_no=0&if_primary_term=1&refresh=true {"@timestamp":4}"#,
    "POST /$S/_rollover",
    r#"POST /_bulk?refresh=true {"create":{"_index":"$S","_id":"9"}}\n{"@timestamp":5}\n"#,
    "GET /_data_stream/$S",
    "GET /_data_stream/$S/_stats",
    r#"POST /$S/_search {"sort":"@timestamp"}"#,
    "GET /$S/_doc/9",
    "DELETE /.ds-ID-a-000003",
    "POST /.ds-ID-a-000003/_close",
    "DELETE /$B",
    "GET /_data_stream/$S",
    "GET /$S/_count",
    "DELETE /_data_stream/$S",
    "GET /.ds-ID-a-000002",
])]
#[case("rollover_the_template_now", &[
    r#"PUT /_index_template/ID-t {"index_patterns":["ID-*"],"data_stream":{},"priority":500,"template":{"settings":{"number_of_replicas":0,"number_of_shards":2},"mappings":{"properties":{"m":{"type":"keyword"}}}}}"#,
    "POST /$S/_rollover",
    "GET /.ds-ID-a-000002/_settings/index.number_of_shards",
    "GET /.ds-ID-a-000002/_mapping",
])]
#[case("rollover_closed", &[
    "POST /$S/_rollover",
    "POST /$B/_close",
    r#"PUT /$S/_create/2 {"@timestamp":1}"#,
    "GET /$S/_search",
    "POST /$S/_open",
])]
#[tokio::test]
async fn rollover(#[case] name: &str, #[case] requests: &[&str]) {
    insta::assert_snapshot!(name, record(requests).await);
}

#[rstest]
#[case("modify", &[
    r#"PUT /old-ID {"settings":{"number_of_replicas":0},"mappings":{"properties":{"@timestamp":{"type":"date"}}}}"#,
    r#"PUT /old-ID/_doc/9?refresh=true {"@timestamp":1,"n":9}"#,
    "POST /$S/_rollover",
    r#"POST /_data_stream/_modify?timeout=5s {"actions":[{"add_backing_index":{"data_stream":"$S","index":"old-ID"}}]}"#,
    r#"POST /_data_stream/_modify {"actions":[{"add_backing_index":{"data_stream":"$S","index":"old-ID"}}]}"#,
    "GET /_data_stream/$S",
    "GET /old-ID/_settings",
    r#"POST /$S/_search {"sort":"@timestamp"}"#,
    r#"POST /_data_stream/_modify {"actions":[{"remove_backing_index":{"data_stream":"$S","index":"$B"}},{"remove_backing_index":{"data_stream":"$S","index":"old-ID"}}]}"#,
    "GET /_data_stream/$S",
    "GET /old-ID/_settings",
    "GET /$S/_count",
    r#"POST /_data_stream/_modify {"actions":[{"add_backing_index":{"data_stream":"$S","index":"$B"}}]}"#,
    "POST /$S/_rollover",
    "GET /_data_stream/$S",
])]
#[case("modify_refused", &[
    "PUT /old-ID",
    r#"POST /_data_stream/_modify {"actions":[{"add_backing_index":{"data_stream":"$S","index":"old-ID"}}]}"#,
    r#"POST /_data_stream/_modify {"actions":[{"add_backing_index":{"data_stream":"$S","index":"none-ID"}}]}"#,
    r#"POST /_data_stream/_modify {"actions":[{"add_backing_index":{"data_stream":"ID-c","index":"old-ID"}}]}"#,
    r#"POST /_data_stream/_modify {"actions":[{"remove_backing_index":{"data_stream":"$S","index":"$B"}}]}"#,
    "POST /$S/_rollover",
    r#"POST /_data_stream/_modify {"actions":[{"remove_backing_index":{"data_stream":"$S","index":".ds-ID-a-000002"}}]}"#,
    r#"POST /_data_stream/_modify {"actions":[{"remove_backing_index":{"data_stream":"$S","index":"old-ID"}}]}"#,
    "POST /_data_stream/_modify",
    r#"POST /_data_stream/_modify {"actions":[]}"#,
    r#"POST /_data_stream/_modify {"actions":{}}"#,
    "POST /_data_stream/_modify?timeout=x {}",
    "POST /_data_stream/_modify?x=1 {}",
])]
#[tokio::test]
async fn modify(#[case] name: &str, #[case] requests: &[&str]) {
    insta::assert_snapshot!(name, record(requests).await);
}
