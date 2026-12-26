//! Alerting monitors that hold each new document against queries, and their findings (ADR 0309).
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/per-document-monitors/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const MONITORS: &str = "/_plugins/_alerting/monitors";

/// Held while a monitor that is not saved is tried: at its end, OpenSearch deletes the queries of all that are tried.
static TRIES: Mutex<()> = Mutex::const_new(());

/// Tells about documents of `indices` that `condition` holds for. It is off, so only `_execute` runs it.
fn monitor(indices: &Value, condition: &str) -> Value {
    json!({
        "type": "monitor",
        "name": "documents",
        "monitor_type": "doc_level_monitor",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"doc_level_input": {"description": "d", "indices": indices, "queries": [
            {"id": "q1", "name": "west", "query": "region:\"us-west-2\"", "tags": ["tag1"]},
            {"id": "q2", "name": "err", "query": "status:>400", "tags": ["bad", "tag1"]},
        ]}}],
        "triggers": [{"document_level_trigger": {
            "id": "t1",
            "name": "both",
            "severity": "1",
            "condition": {"script": {"source": condition, "lang": "painless"}},
            "actions": [],
        }}],
    })
}

async fn created(method: &str, path: &str, body: &Value) -> Value {
    let (status, answer) = call(method, path, Some(&body.to_string())).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    answer
}

async fn fresh_index() -> String {
    let index = unique_name("watched");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"region": {"type": "keyword"}, "status": {"type": "long"}}},
    });
    assert!(put_index(&index, Some(&body)).await.status().is_success());
    index
}

/// Writes a document that matches both queries, one that matches `west`, one that matches `err`, and one for none, with
/// ids that start with `start`.
async fn write(index: &str, start: &str) {
    let documents = [
        json!({"region": "us-west-2", "status": 500}),
        json!({"region": "us-west-2", "status": 200}),
        json!({"region": "eu", "status": 404}),
        json!({"region": "eu", "status": 1}),
    ];
    for (at, document) in documents.iter().enumerate() {
        let path = format!("/{index}/_doc/{start}{at}?refresh=true");
        created("PUT", &path, document).await;
    }
}

/// The part of a run's answer that is not about its time.
fn shown(run: &Value) -> Value {
    json!([run["error"], run["input_results"], run["trigger_results"]])
}

#[tokio::test]
async fn a_run_tells_about_the_documents_since_the_last() {
    let index = fresh_index().await;
    write(&index, "old").await;
    let monitor = monitor(&json!([index]), "query[name=west] && query[tag=bad]");
    let made = created("POST", MONITORS, &monitor).await;
    let id = made["_id"].as_str().unwrap();
    let execute = format!("{MONITORS}/{id}/_execute");
    let expected = |start: &str, is_new: bool| {
        let name = |at: usize| format!("{start}{at}|{index}");
        let (found, picked) = if is_new {
            let found = json!({"q1": [name(0), name(1)], "q2": [name(0), name(2)]});
            (found, json!([name(0)]))
        } else {
            (json!({}), json!([]))
        };
        json!([
            null,
            {"results": [found], "ppl_query_results": [], "ppl_num_results": null, "error": null},
            {"t1": {"name": "both", "triggeredDocs": picked, "action_results": {}, "error": null}},
        ])
    };
    let dry = ok("POST", &format!("{execute}?dryrun=true"), None).await;
    let first = ok("POST", &execute, None).await;
    write(&index, "new").await;
    let second = ok("POST", &execute, None).await;
    let third = ok("POST", &execute, None).await;
    let alerts = ok("GET", &format!("{MONITORS}/alerts?monitorId={id}"), None).await;
    let findings = "/_plugins/_alerting/findings/_search";
    let alert = &alerts["alerts"][0];
    let finding = alert["finding_ids"][0].as_str().unwrap();
    let findings = ok("GET", &format!("{findings}?findingId={finding}"), None).await;
    ok("DELETE", &format!("{MONITORS}/{id}"), None).await;
    delete_index_quietly(&index).await;

    assert_eq!(shown(&dry), expected("old", true));
    assert_eq!(shown(&first), expected("", false));
    assert_eq!(shown(&second), expected("new", true));
    assert_eq!(shown(&third), expected("", false));
    assert_eq!(alerts["totalAlerts"], 1);
    let about = json!([
        alert["state"],
        alert["related_doc_ids"],
        alert["trigger_id"],
        alert["severity"]
    ]);
    assert_eq!(
        about,
        json!(["ACTIVE", [format!("new0|{index}")], "t1", "1"])
    );
    assert_eq!(findings["total_findings"], 1);
    let mut found = findings["findings"][0]["finding"].clone();
    for name in ["timestamp", "execution_id"] {
        assert!(!found[name].take().is_null());
    }
    let expected = json!({
        "id": finding,
        "related_doc_ids": ["new0"],
        "correlated_doc_ids": ["new0"],
        "monitor_id": id,
        "monitor_name": "documents",
        "index": index,
        "queries": made["monitor"]["inputs"][0]["doc_level_input"]["queries"],
        "timestamp": null,
        "execution_id": null,
    });
    assert_eq!(found, expected);
    let document = &findings["findings"][0]["document_list"][0];
    let source: Value = serde_json::from_str(document["document"].as_str().unwrap()).unwrap();
    assert_eq!(source, json!({"region": "us-west-2", "status": 500}));
    assert_eq!(
        json!([document["index"], document["id"], document["found"]]),
        json!([index, "new0", true])
    );
}

/// A run that is only tried, and the documents that the condition picks.
#[rstest]
#[case::name("query[name=west]", &[0, 1])]
#[case::not("!query[name=west]", &[2])]
#[case::either("query[name=west] || query[name=err]", &[0, 1, 2])]
#[case::one_without_the_other("query[name=west] && !query[name=err]", &[1])]
#[case::neither("!(query[name=west] || query[name=err])", &[])]
#[case::and_before_or("query[name=west] && query[name=err] || query[tag=bad]", &[0, 2])]
#[case::id("query[id=q1]", &[0, 1])]
#[case::unknown("query[name=zz]", &[])]
#[case::not_unknown("!query[name=zz]", &[0, 1, 2])]
#[case::spaces("query[name = we st]", &[0, 1])]
#[tokio::test]
async fn a_condition_picks_documents(#[case] condition: &str, #[case] picked: &[usize]) {
    let index = fresh_index().await;
    write(&index, "").await;
    let body = monitor(&json!([index]), condition).to_string();
    let alone = TRIES.lock().await;
    let run = ok(
        "POST",
        &format!("{MONITORS}/_execute?dryrun=true"),
        Some(&body),
    )
    .await;
    drop(alone);
    delete_index_quietly(&index).await;
    let picked: Vec<String> = picked.iter().map(|at| format!("{at}|{index}")).collect();
    assert_eq!(run["trigger_results"]["t1"]["triggeredDocs"], json!(picked));
}

#[tokio::test]
async fn a_monitor_is_shown_with_its_defaults() {
    let index = fresh_index().await;
    let mut body = monitor(&json!([index]), "return true");
    body["inputs"][0] = json!({"doc_level_input": {"indices": [index], "queries": [
        {"id": "q1", "name": "we st", "query": "x"},
        {"id": "q2", "name": "err", "query": "x", "fields": ["region"], "query_field_names": ["region"], "tags": [""]},
    ]}});
    let made = created("POST", MONITORS, &body).await;
    ok(
        "DELETE",
        &format!("{MONITORS}/{}", made["_id"].as_str().unwrap()),
        None,
    )
    .await;
    delete_index_quietly(&index).await;
    let expected = json!([{"doc_level_input": {
        "description": "",
        "indices": [index],
        "queries": [
            {"id": "q1", "name": "we st", "fields": [], "query": "x", "tags": [], "query_field_names": []},
            {"id": "q2", "name": "err", "fields": ["region"], "query": "x", "tags": [""], "query_field_names": ["region"]},
        ],
        "fan_out_enabled": true,
    }}]);
    assert_eq!(made["monitor"]["inputs"], expected);
    assert_eq!(made["monitor"]["triggers"], body["triggers"]);
}

/// What replaces a part of the monitor, by its place.
#[rstest]
#[case::long_name(
    "/inputs/0/doc_level_input/queries/0/name",
    json!("x".repeat(257)),
    &format!("The query name, {}, should be between 1 - 256 characters.", "x".repeat(257))
)]
#[case::empty_name(
    "/inputs/0/doc_level_input/queries/0/name",
    json!(""),
    "The query name, , should be between 1 - 256 characters."
)]
#[case::tag(
    "/inputs/0/doc_level_input/queries/0/tags",
    json!(["a b"]),
    "The query tag, a b, contains an invalid character: [' ','[',']','{','}','(',')']"
)]
#[case::two_inputs("/inputs", json!([{"doc_level_input": {}}, {"doc_level_input": {}}]), "Monitors can only have 1 search input.")]
#[case::language(
    "/triggers/0/document_level_trigger/condition/script/lang",
    json!("mustache"),
    "Invalid script language. Allowed languages are [painless]"
)]
#[case::trigger(
    "/triggers/0",
    json!({"query_level_trigger": {"id": "t", "name": "n", "severity": "1", "actions": [],
        "condition": {"script": {"source": "return true", "lang": "painless"}}}}),
    "Incompatible trigger [t] for monitor type [doc_level_monitor]"
)]
#[tokio::test]
async fn a_bad_monitor_is_refused(#[case] place: &str, #[case] value: Value, #[case] reason: &str) {
    let mut body = monitor(&json!(["anything"]), "return true");
    *body.pointer_mut(place).unwrap() = value;
    let (status, answer) = call("POST", MONITORS, Some(&body.to_string())).await;
    let expected = json!({
        "error": {
            "root_cause": [{"type": "alerting_exception", "reason": reason}],
            "type": "alerting_exception",
            "reason": reason,
            "caused_by": {
                "type": "exception",
                "reason": format!("java.lang.IllegalArgumentException: {reason}"),
            },
        },
        "status": 400,
    });
    assert_eq!((status, answer), (StatusCode::BAD_REQUEST, expected));
}

#[tokio::test]
async fn an_index_has_to_be_there_and_named_in_full() {
    let index = fresh_index().await;
    let missing = unique_name("missing");
    let ask = |indices: Value| async move {
        let body = monitor(&indices, "return true").to_string();
        call("POST", MONITORS, Some(&body)).await
    };
    let absent = ask(json!([index, missing])).await;
    let patterns = [
        ask(json!(["wat*"])).await,
        ask(json!(["_all"])).await,
        ask(json!(["<x-{now/d}>"])).await,
    ];
    delete_index_quietly(&index).await;
    let reason = format!("Configured indices are not found: [{missing}]");
    let cause = format!("org.opensearch.index.IndexNotFoundException: no such index [{missing}]");
    let expected = json!({
        "error": {
            "root_cause": [{"type": "alerting_exception", "reason": reason}],
            "type": "alerting_exception",
            "reason": reason,
            "caused_by": {"type": "exception", "reason": cause},
        },
        "status": 404,
    });
    assert_eq!(absent, (StatusCode::NOT_FOUND, expected));
    let kind = "action_request_validation_exception";
    let reason = "Validation Failed: 1: Index patterns are not supported for doc level monitors.;";
    let expected = json!({
        "error": {"root_cause": [{"type": kind, "reason": reason}], "type": kind, "reason": reason},
        "status": 400,
    });
    for pattern in patterns {
        assert_eq!(pattern, (StatusCode::BAD_REQUEST, expected.clone()));
    }
}
