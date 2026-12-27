//! Document-level monitors and their findings (ADR 0309).

use rstest::rstest;
use serde_json::{Value, json};

use super::{App, MONITORS, wait};

const FINDINGS: &str = "GET /_plugins/_alerting/findings/_search";

/// Tells about each new error in `indices`; it is off, so only `_execute` runs it.
pub fn each_error(indices: &Value) -> Value {
    json!({
        "type": "monitor",
        "name": "each error",
        "monitor_type": "doc_level_monitor",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"doc_level_input": {"indices": indices, "queries": [
            {"id": "q1", "name": "error", "query": "level:error", "tags": ["bad"]},
            {"id": "q2", "name": "h9", "query": "host:h9"},
        ]}}],
        "triggers": [{"document_level_trigger": {
            "id": "t1",
            "name": "bad",
            "severity": "1",
            "condition": {"script": {"source": "query[tag=bad]", "lang": "painless"}},
            "actions": [{
                "id": "a1",
                "name": "tell",
                "destination_id": "hook",
                "message_template": {"source": "{{#ctx.alerts}}{{related_doc_ids}} on \
                    {{#sample_documents}}{{_source.host}}{{/sample_documents}}{{/ctx.alerts}}"},
            }],
        }}],
    })
}

/// The documents that a run found for each query.
pub fn by_query(run: &Value) -> &Value {
    assert_eq!(run["error"], Value::Null, "{run}");
    &run["input_results"]["results"][0]
}

impl App {
    /// The documents of the findings, and the names of the queries of each.
    async fn findings(&self, params: &str) -> Vec<(String, Vec<String>)> {
        let found = self.ok(&format!("{FINDINGS}{params}"), None).await;
        let list = found["findings"].as_array().expect("findings");
        let mut findings: Vec<_> = list
            .iter()
            .map(|one| {
                let finding = &one["finding"];
                let queries = finding["queries"].as_array().expect("queries").iter();
                let name = |query: &Value| query["name"].as_str().expect("a name").to_owned();
                let document = finding["related_doc_ids"][0].as_str().expect("an id");
                (document.to_owned(), queries.map(name).collect())
            })
            .collect();
        findings.sort();
        findings
    }
}

fn error(id: &str) -> (String, Vec<String>) {
    (id.to_owned(), vec!["error".to_owned()])
}

#[tokio::test]
async fn each_new_document_that_matches_is_told_once() {
    let app = App::start().await;
    let id = app.create(each_error(&json!(["logs"]))).await;
    let run = app.run(&id).await;
    assert_eq!(by_query(&run), &json!({}), "what was there is old");
    for (document, level) in [("7", "error"), ("8", "ok"), ("9", "ok")] {
        app.log(document, level).await;
    }
    let run = app.run(&id).await;
    assert_eq!(by_query(&run), &json!({"q1": ["7|logs"], "q2": ["9|logs"]}));
    assert_eq!(
        run["trigger_results"]["t1"]["triggeredDocs"],
        json!(["7|logs"])
    );
    assert_eq!(by_query(&app.run(&id).await), &json!({}));
    assert_eq!(app.heard(), ["7|logs on h7"]);

    app.log("0", "error").await;
    let run = app.run(&id).await;
    assert_eq!(
        by_query(&run),
        &json!({"q1": ["0|logs"]}),
        "a change is new"
    );

    let (alerts, total) = app.alerts(&format!("?monitorId={id}")).await;
    assert_eq!(total, 2);
    let mut about: Vec<&Value> = alerts
        .iter()
        .map(|alert| &alert["related_doc_ids"])
        .collect();
    about.sort_by_key(ToString::to_string);
    assert_eq!(about, [&json!(["0|logs"]), &json!(["7|logs"])]);
    let h9 = ("9".to_owned(), vec!["h9".to_owned()]);
    assert_eq!(app.findings("").await, [error("0"), error("7"), h9]);
}

#[tokio::test]
async fn a_finding_shows_its_document_while_it_is_there() {
    let app = App::start().await;
    let id = app.create(each_error(&json!(["logs"]))).await;
    app.log("7", "error").await;
    app.log("8", "error").await;
    app.run(&id).await;
    app.ok("DELETE /logs/_doc/8?refresh=true", None).await;
    let (alerts, _) = app.alerts(&format!("?monitorId={id}")).await;
    for alert in alerts {
        let finding = alert["finding_ids"][0].as_str().expect("an id");
        let found = app
            .ok(&format!("{FINDINGS}?findingId={finding}"), None)
            .await;
        let document = &found["findings"][0]["document_list"][0];
        let is_there = document["id"] == "7";
        assert_eq!(found["total_findings"], 1);
        assert_eq!(document["found"], is_there);
        let source = if is_there {
            r#"{"host":"h7","level":"error"}"#
        } else {
            ""
        };
        assert_eq!(document["document"], source);
    }
    assert_eq!(app.findings("?size=1").await.len(), 1);
    assert_eq!(app.findings("?searchString=bad").await.len(), 2);
    assert_eq!(app.findings("?searchString=nothing").await.len(), 0);
}

/// No later run looks at the document, so nothing is left to do about the alert.
#[tokio::test]
async fn an_acknowledged_alert_goes_into_the_history() {
    let app = App::start().await;
    let id = app.create(each_error(&json!(["logs"]))).await;
    app.log("7", "error").await;
    app.run(&id).await;
    let one = format!("?monitorId={id}");
    let (alerts, _) = app.alerts(&one).await;
    let request = format!("POST {MONITORS}/{id}/_acknowledge/alerts");
    let named = json!({"alerts": [alerts[0]["id"]]});
    let answer = app.ok(&request, Some(named.clone())).await;
    assert_eq!(answer["success"], named["alerts"]);
    assert_eq!(app.states(&one).await, ["ACKNOWLEDGED"]);
    let open = app
        .ok("GET /.opendistro-alerting-alerts/_count", None)
        .await;
    assert_eq!(open["count"], 0);
    let again = app.ok(&request, Some(named)).await;
    assert_eq!(again["success"], json!([]));
}

/// The next index of an alias is new as a whole; an index that was there before is looked at from now on.
#[tokio::test]
async fn an_alias_is_followed_to_its_new_indices() {
    let app = App::start().await;
    app.ok("PUT /logs/_alias/all", None).await;
    let id = app.create(each_error(&json!(["all"]))).await;
    let document = json!({"level": "error", "host": "h1"});
    app.ok("PUT /logs-2/_doc/a?refresh=true", Some(document))
        .await;
    app.ok("PUT /logs-2/_alias/all", None).await;
    assert_eq!(by_query(&app.run(&id).await), &json!({"q1": ["a|logs-2"]}));
    assert_eq!(by_query(&app.run(&id).await), &json!({}));
}

/// The alias shows only a part of its index, so the monitor sees no more.
#[tokio::test]
async fn the_filter_of_an_alias_counts() {
    let app = App::start().await;
    let alias = json!({"filter": {"term": {"host.keyword": "h8"}}});
    app.ok("PUT /logs/_alias/some", Some(alias)).await;
    let id = app.create(each_error(&json!(["some", "logs"]))).await;
    app.log("7", "error").await;
    app.log("8", "error").await;
    assert_eq!(by_query(&app.run(&id).await), &json!({"q1": ["8|logs"]}));
}

#[tokio::test]
async fn an_index_with_many_shards_is_looked_through() {
    let app = App::start().await;
    let shards = json!({"settings": {"number_of_shards": 3, "number_of_replicas": 0}});
    app.ok("PUT /wide", Some(shards)).await;
    let id = app.create(each_error(&json!(["wide"]))).await;
    let mut expected = Vec::new();
    for round in 0..2 {
        for at in 0..6 {
            let document = json!({"level": "error", "host": "h1"});
            let path = format!("PUT /wide/_doc/{round}{at}?refresh=true");
            app.ok(&path, Some(document)).await;
            expected.push(format!("{round}{at}|wide"));
        }
        let run = app.run(&id).await;
        let found = by_query(&run)["q1"].as_array().expect("documents");
        let mut found: Vec<&str> = found.iter().filter_map(Value::as_str).collect();
        found.sort_unstable();
        assert_eq!(found, expected);
        expected.clear();
    }
}

/// A run that is only tried shows what the monitor would find in all documents, and keeps nothing.
#[tokio::test]
async fn a_dry_run_looks_at_every_document() {
    let app = App::start().await;
    let monitor = each_error(&json!(["logs"]));
    let expected = json!({"q1": ["0|logs", "2|logs"]});
    let tried = app
        .ok(
            &format!("POST {MONITORS}/_execute?dryrun=true"),
            Some(monitor.clone()),
        )
        .await;
    assert_eq!(by_query(&tried), &expected);
    let id = app.create(monitor).await;
    let dry = app
        .ok(&format!("POST {MONITORS}/{id}/_execute?dryrun=true"), None)
        .await;
    assert_eq!(by_query(&dry), &expected);
    assert_eq!(by_query(&app.run(&id).await), &json!({}));
    assert!(app.heard().is_empty());
    assert_eq!(app.alerts("").await.1, 0);
    assert!(app.findings("").await.is_empty());
}

/// The failure is one alert until a run succeeds, which goes on where the last one that did ended.
#[tokio::test]
async fn a_run_that_fails_is_one_alert_and_misses_nothing() {
    let app = App::start().await;
    let id = app.create(each_error(&json!(["logs"]))).await;
    app.log("7", "error").await;
    app.ok("POST /logs/_close", None).await;
    let one = format!("?monitorId={id}");
    for _ in 0..2 {
        let run = app.run(&id).await;
        assert!(run["error"].is_string(), "{run}");
        assert_eq!(app.states(&one).await, ["ERROR"]);
    }
    app.ok("POST /logs/_open", None).await;
    assert_eq!(by_query(&app.run(&id).await), &json!({"q1": ["7|logs"]}));
    let mut states = app.states(&one).await;
    states.sort();
    assert_eq!(states, ["ACTIVE", "COMPLETED"]);
}

/// A changed monitor goes on where it was, and looks at an index that it gets from now on.
#[tokio::test]
async fn a_changed_monitor_goes_on() {
    let app = App::start().await;
    let document = json!({"level": "error", "host": "h1"});
    app.ok("PUT /more/_doc/old?refresh=true", Some(document.clone()))
        .await;
    let id = app.create(each_error(&json!(["logs"]))).await;
    app.log("7", "error").await;
    let change = format!("PUT {MONITORS}/{id}");
    app.ok(&change, Some(each_error(&json!(["logs", "more"]))))
        .await;
    app.ok("PUT /more/_doc/new?refresh=true", Some(document))
        .await;
    let run = app.run(&id).await;
    assert_eq!(by_query(&run), &json!({"q1": ["7|logs", "new|more"]}));

    let mut without_trigger = each_error(&json!(["logs", "more"]));
    without_trigger["triggers"] = json!([]);
    app.ok(&change, Some(without_trigger)).await;
    app.run(&id).await;
    let states = app.states(&format!("?monitorId={id}")).await;
    assert_eq!(states, ["DELETED", "DELETED"]);
}

#[tokio::test]
async fn a_removed_monitor_leaves_no_position() {
    let app = App::start().await;
    let id = app.create(each_error(&json!(["logs"]))).await;
    let positions = "GET /.opendistro-alerting-config/_count";
    assert_eq!(app.ok(positions, None).await["count"], 1);
    app.ok(&format!("DELETE {MONITORS}/{id}"), None).await;
    assert_eq!(app.ok(positions, None).await["count"], 0);
}

#[rstest]
#[case::pattern(
    json!(["lo*"]),
    "level:error",
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: Index patterns are not supported for doc level monitors.;"
)]
#[case::every_index(
    json!(["_all"]),
    "level:error",
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: Index patterns are not supported for doc level monitors.;"
)]
#[case::missing(
    json!(["logs", "nope"]),
    "level:error",
    404,
    "alerting_exception",
    "Configured indices are not found: [nope]"
)]
#[case::a_query_that_cannot_be_read(
    json!(["logs"]),
    "level:(",
    400,
    "alerting_exception",
    "Failed to parse query [level:(]"
)]
#[tokio::test]
async fn what_cannot_be_watched_is_refused(
    #[case] indices: Value,
    #[case] query: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let app = App::start().await;
    let mut monitor = each_error(&indices);
    monitor["inputs"][0]["doc_level_input"]["queries"][0]["query"] = json!(query);
    let (_, answer) = app.call(&format!("POST {MONITORS}"), Some(monitor)).await;
    let error = &answer["error"];
    assert_eq!(
        (&answer["status"], &error["type"], &error["reason"]),
        (&json!(status), &json!(kind), &json!(reason)),
        "{answer}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_that_is_on_tells_by_itself() {
    let app = App::start().await;
    let mut monitor = each_error(&json!(["logs"]));
    monitor["enabled"] = json!(true);
    monitor["schedule"]["period"]["unit"] = json!("SECONDS");
    let id = app.create(monitor).await;
    app.log("7", "error").await;
    wait(&app, &format!("?monitorId={id}"), "ACTIVE").await;
    assert_eq!(app.heard(), ["7|logs on h7"]);
}
