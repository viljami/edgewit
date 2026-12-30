//! `_plugins/_alerting` (ADR 0195), with the answers of OpenSearch 3.10.1.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::http::{Method, StatusCode};
use axum_test::TestServer;
use edgewit::{alerting::run, forward::run::Source, node::Node};
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

mod comments;
mod conditions;
mod documents;
mod ppl;
mod refusals;
mod workflows;

const MONITORS: &str = "/_plugins/_alerting/monitors";

/// How long the job may take to do something.
const PATIENCE: Duration = Duration::from_secs(20);

struct App {
    server: TestServer,
    /// The messages that the channel `hook` got.
    heard: Arc<Mutex<Vec<String>>>,
    _data: TempDir,
}

impl App {
    /// A node with its job, a channel, and three documents of which two are errors.
    async fn start() -> Self {
        let data = tempfile::tempdir().expect("a directory");
        let catalog = Catalog::open(data.path()).expect("a catalog");
        let engine = Arc::new(Engine::new(Arc::new(catalog), data.path(), 15 << 20));
        engine.recover().expect("an empty directory");
        let node = Arc::new(Node {
            data_dir: data.path().to_owned(),
            ..Node::default()
        });
        let api = edgewit::app_with(Arc::clone(&engine), Arc::clone(&node));
        let source = Source {
            engine,
            node,
            cluster: None,
        };
        run::start(source, api.clone());
        let heard = Arc::default();
        let app = Self {
            server: TestServer::new(api),
            heard: Arc::clone(&heard),
            _data: data,
        };
        let channel = json!({"config_id": "hook", "config": {"name": "hook", "config_type": "webhook",
            "webhook": {"url": listen(heard).await}}});
        app.ok("POST /_plugins/_notifications/configs", Some(channel))
            .await;
        for (id, level) in [("0", "error"), ("1", "ok"), ("2", "error")] {
            app.log(id, level).await;
        }
        app
    }

    async fn call(&self, request: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let method = Method::from_bytes(method.as_bytes()).expect("a method");
        let mut request = self.server.method(method, path);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let answer = request.await;
        let text = answer.text();
        let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (answer.status_code(), body)
    }

    async fn ok(&self, request: &str, body: Option<Value>) -> Value {
        let (status, answer) = self.call(request, body).await;
        assert!(status.is_success(), "{request}: {status} {answer}");
        answer
    }

    async fn log(&self, id: &str, level: &str) {
        let document = json!({"level": level, "host": format!("h{id}")});
        self.ok(&format!("PUT /logs/_doc/{id}?refresh=true"), Some(document))
            .await;
    }

    /// Makes `monitor` and answers its id.
    async fn create(&self, monitor: Value) -> String {
        let made = self.ok(&format!("POST {MONITORS}"), Some(monitor)).await;
        made["_id"].as_str().expect("an id").to_owned()
    }

    async fn run(&self, id: &str) -> Value {
        self.ok(&format!("POST {MONITORS}/{id}/_execute"), None)
            .await
    }

    /// The alerts for `query`: the state of each and how many there are.
    async fn alerts(&self, query: &str) -> (Vec<Value>, u64) {
        let found = self
            .ok(&format!("GET {MONITORS}/alerts{query}"), None)
            .await;
        let alerts = found["alerts"].as_array().expect("alerts").clone();
        (alerts, found["totalAlerts"].as_u64().expect("a number"))
    }

    async fn states(&self, query: &str) -> Vec<String> {
        let (alerts, _) = self.alerts(query).await;
        let state = |alert: &Value| alert["state"].as_str().expect("a state").to_owned();
        alerts.iter().map(state).collect()
    }

    fn heard(&self) -> Vec<String> {
        self.heard.lock().expect("lock").clone()
    }
}

/// Starts a web server that keeps what it hears, and answers its URL.
async fn listen(heard: Arc<Mutex<Vec<String>>>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}/", listener.local_addr().expect("an address"));
    let sink = axum::Router::new().fallback(move |body: String| async move {
        heard.lock().expect("lock").push(body);
    });
    tokio::spawn(async move { axum::serve(listener, sink).await });
    url
}

/// Tells about errors in `logs` when there is more than one; it is off, so only `_execute` runs it.
fn many_errors() -> Value {
    json!({
        "type": "monitor",
        "name": "errors",
        "monitor_type": "query_level_monitor",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"search": {"indices": ["logs"], "query": {"query": {"match": {"level": "error"}}}}}],
        "triggers": [{"query_level_trigger": {
            "id": "T",
            "name": "many",
            "severity": "1",
            "condition": {"script": {"source": "ctx.results[0].hits.total.value > 1", "lang": "painless"}},
            "actions": [{
                "id": "A",
                "name": "tell",
                "destination_id": "hook",
                "message_template": {"source": "{{ctx.monitor.name}}: {{ctx.results.0.hits.total.value}}"},
                "throttle_enabled": false,
            }],
        }}],
    })
}

#[tokio::test]
async fn a_monitor_is_made_changed_found_and_removed() {
    let app = App::start().await;
    let (status, made) = app
        .call(&format!("POST {MONITORS}"), Some(many_errors()))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(
        (&made["_version"], &made["_primary_term"]),
        (&json!(1), &json!(1))
    );
    let id = made["_id"].as_str().expect("an id");
    let one = format!("{MONITORS}/{id}");
    let mut shown = app.ok(&format!("GET {one}"), None).await;
    let workflows = shown
        .as_object_mut()
        .expect("an object")
        .remove("associated_workflows");
    assert_eq!((workflows, &shown), (Some(json!([])), &made));

    let mut changed = many_errors();
    changed["name"] = json!("new name");
    let known = format!("?if_seq_no={}&if_primary_term=1", made["_seq_no"]);
    let after = app
        .ok(&format!("PUT {one}{known}"), Some(changed.clone()))
        .await;
    assert_eq!(
        (&after["_version"], &after["monitor"]["name"]),
        (&json!(2), &json!("new name"))
    );
    let (status, answer) = app.call(&format!("PUT {one}{known}"), Some(changed)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let reason =
        format!("Document version conflict putting {id} in index .opendistro-alerting-config");
    assert_eq!(answer["error"]["reason"], json!(reason));

    let query = json!({"query": {"match": {"monitor.name": "new"}}});
    for method in ["GET", "POST"] {
        let found = app
            .ok(&format!("{method} {MONITORS}/_search"), Some(query.clone()))
            .await;
        assert_eq!(found["hits"]["total"]["value"], 1);
        let hit = &found["hits"]["hits"][0];
        assert_eq!(
            (&hit["_id"], &hit["_source"]),
            (&json!(id), &after["monitor"])
        );
        assert_eq!((&hit["_version"], hit.get("monitor")), (&json!(2), None));
    }

    let gone = app.ok(&format!("DELETE {one}"), None).await;
    assert_eq!(gone, json!({"_id": id, "_version": 3}));
    let (status, _) = app.call(&format!("GET {one}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

fn with(change: impl FnOnce(&mut Value)) -> Value {
    let mut monitor = many_errors();
    change(&mut monitor);
    monitor
}

#[tokio::test]
async fn an_alert_is_told_acknowledged_and_completed() {
    let app = App::start().await;
    assert_eq!(app.alerts("").await, (vec![], 0));
    let id = app.create(many_errors()).await;
    let one = format!("?monitorId={id}");

    let answer = app.run(&id).await;
    let trigger = &answer["trigger_results"]["T"];
    assert_eq!(
        (&trigger["name"], &trigger["triggered"]),
        (&json!("many"), &json!(true))
    );
    let action = &trigger["action_results"]["A"];
    assert_eq!(action["output"]["message"], "errors: 2");
    let delivery = action["output"]["messageId"].as_str().expect("a text");
    let delivery: Value = serde_json::from_str(delivery).expect("JSON");
    assert_eq!(
        delivery["event_source"]["title"],
        "Alerting-Notification Action"
    );
    assert_eq!(delivery["status_list"][0]["config_id"], "hook");
    assert_eq!(app.heard(), ["errors: 2"]);

    let (alerts, total) = app.alerts(&one).await;
    let alert = &alerts[0];
    assert_eq!(
        (total, &alert["state"], &alert["version"]),
        (1, &json!("ACTIVE"), &json!(1))
    );
    assert_eq!(alert["action_execution_results"][0]["action_id"], "A");
    let alert = alert["id"].as_str().expect("an id");

    let acknowledge = format!("POST {MONITORS}/{id}/_acknowledge/alerts");
    let answer = app
        .ok(&acknowledge, Some(json!({"alerts": [alert, "zz"]})))
        .await;
    let expected = json!({"success": [alert], "failed": [
        {"zz": {"failed_reason": "Alert: zz does not exist (it may have already completed)."}}
    ]});
    assert_eq!(answer, expected);
    let answer = app.ok(&acknowledge, Some(json!({"alerts": [alert]}))).await;
    let expected = json!({"success": [], "failed": [
        {alert: {"failed_reason": "Alert has already been acknowledged."}}
    ]});
    assert_eq!(answer, expected);

    // Nobody is told again while somebody takes care of it.
    app.run(&id).await;
    assert_eq!(app.heard().len(), 1);
    assert_eq!(
        app.states(&format!("{one}&alertState=ACKNOWLEDGED")).await,
        ["ACKNOWLEDGED"]
    );

    app.ok("DELETE /logs/_doc/0?refresh=true", None).await;
    let answer = app.run(&id).await;
    assert_eq!(answer["trigger_results"]["T"]["triggered"], false);
    assert_eq!(app.states(&one).await, ["COMPLETED"]);
    let (alerts, _) = app.alerts(&one).await;
    assert_eq!(alerts[0]["id"], alert);
    assert!(alerts[0]["end_time"].is_i64());

    // The next one is another alert.
    app.log("0", "error").await;
    app.run(&id).await;
    let mut states = app.states(&one).await;
    states.sort();
    assert_eq!(states, ["ACTIVE", "COMPLETED"]);
    assert_eq!(app.heard().len(), 2);
}

#[tokio::test]
async fn a_dry_run_and_a_monitor_that_is_not_stored_keep_no_alert() {
    let app = App::start().await;
    let id = app.create(many_errors()).await;
    let answer = app
        .ok(&format!("POST {MONITORS}/{id}/_execute?dryrun=true"), None)
        .await;
    let output = &answer["trigger_results"]["T"]["action_results"]["A"]["output"];
    assert_eq!(output, &json!({"subject": "", "message": "errors: 2"}));
    assert_eq!(app.heard(), [""; 0]);

    let answer = app
        .ok(&format!("POST {MONITORS}/_execute"), Some(many_errors()))
        .await;
    assert_eq!(answer["trigger_results"]["T"]["triggered"], true);
    assert_eq!(app.heard(), ["errors: 2"]);
    assert_eq!(app.alerts("").await.1, 0);
}

/// As OpenSearch 3.10: a message that reads a result the failed search did not give is refused before its channel is
/// looked for.
#[rstest]
#[case::a_message_without_results(
    "{{ctx.monitor.name}}",
    "Unable to find a Notification Channel or Destination config with id [nope]"
)]
#[case::a_message_that_reads_one(
    "{{ctx.results.0.hits.total.value}}",
    "Failed to get value for ctx.results.0.hits.total.value @[query-template:1]"
)]
#[tokio::test]
async fn a_run_that_fails_makes_an_alert_that_says_why(#[case] message: &str, #[case] error: &str) {
    let app = App::start().await;
    let monitor = with(|monitor| {
        monitor["inputs"][0]["search"]["query"] = json!({"query": {"zzz": {}}});
        let trigger = &mut monitor["triggers"][0]["query_level_trigger"];
        trigger["actions"][0]["destination_id"] = json!("nope");
        trigger["actions"][0]["message_template"]["source"] = json!(message);
    });
    let id = app.create(monitor).await;
    let answer = app.run(&id).await;
    let reason = answer["input_results"]["error"].as_str().expect("an error");
    assert!(reason.contains("zzz"), "{reason}");
    let action = &answer["trigger_results"]["T"]["action_results"]["A"];
    assert_eq!(
        (&action["error"], &action["output"]),
        (&json!(error), &json!({}))
    );
    let (alerts, _) = app.alerts(&format!("?monitorId={id}")).await;
    assert_eq!(alerts[0]["state"], "ERROR");
    assert_eq!(
        alerts[0]["error_message"],
        format!("Failed fetching inputs:\n{reason}")
    );
}

#[tokio::test]
async fn each_bucket_has_an_alert_through_all_pages_of_a_composite() {
    let app = App::start().await;
    let monitor = json!({
        "name": "hosts",
        "monitor_type": "bucket_level_monitor",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"search": {"indices": ["logs"], "query": {"size": 0, "aggs": {"hosts": {
            "composite": {"size": 1, "sources": [{"host": {"terms": {"field": "host.keyword"}}}]},
        }}}}}],
        "triggers": [{"bucket_level_trigger": {
            "id": "B",
            "name": "any",
            "severity": "2",
            "condition": {
                "buckets_path": {"n": "_count"},
                "parent_bucket_path": "hosts",
                "script": {"source": "params.n > 0"},
            },
            "actions": [{
                "id": "A",
                "name": "tell",
                "destination_id": "hook",
                "message_template": {"source": "{{#ctx.newAlerts}}{{bucket_keys}}{{/ctx.newAlerts}}"},
            }],
        }}],
    });
    let id = app.create(monitor).await;
    let answer = app.run(&id).await;
    let picked = &answer["input_results"]["results"][0]["aggregations"]["B"];
    assert_eq!(
        picked,
        &json!({"parent_bucket_path": "hosts", "bucket_indices": [0, 1, 2]})
    );
    assert_eq!(app.heard(), ["h0", "h1", "h2"]);
    let (alerts, total) = app.alerts("?severityLevel=2&size=1").await;
    assert_eq!((alerts.len(), total), (1, 3));

    app.ok("DELETE /logs/_doc/1?refresh=true", None).await;
    app.run(&id).await;
    let (alerts, _) = app.alerts("?alertState=COMPLETED").await;
    assert_eq!(alerts[0]["agg_alert_content"]["bucket_keys"], json!(["h1"]));
}

#[tokio::test]
async fn a_cluster_metrics_monitor_looks_at_an_api() {
    let app = App::start().await;
    let monitor = with(|monitor| {
        monitor["monitor_type"] = json!("cluster_metrics_monitor");
        monitor["inputs"] =
            json!([{"uri": {"api_type": "CLUSTER_HEALTH", "path": "_cluster/health"}}]);
        let trigger = &mut monitor["triggers"][0]["query_level_trigger"];
        trigger["condition"]["script"]["source"] = json!("ctx.results[0].number_of_nodes == 1");
        trigger["actions"] = json!([]);
    });
    let answer = app
        .ok(&format!("POST {MONITORS}/_execute"), Some(monitor))
        .await;
    assert_eq!(
        answer["trigger_results"]["T"]["triggered"], true,
        "{answer}"
    );
}

/// Waits until `query` finds an alert in `state`.
async fn wait(app: &App, query: &str, state: &str) {
    let start = Instant::now();
    while app.states(query).await != [state] {
        assert!(start.elapsed() < PATIENCE, "no alert is {state}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_that_is_on_runs_by_itself_until_it_is_removed() {
    let app = App::start().await;
    let monitor = with(|monitor| {
        monitor["enabled"] = json!(true);
        monitor["schedule"]["period"]["unit"] = json!("SECONDS");
        let action = &mut monitor["triggers"][0]["query_level_trigger"]["actions"][0];
        action["throttle_enabled"] = json!(true);
        action["throttle"] = json!({"value": 10, "unit": "MINUTES"});
    });
    let id = app.create(monitor).await;
    let one = format!("?monitorId={id}");
    wait(&app, &one, "ACTIVE").await;
    let stats = app.ok("GET /_plugins/_alerting/stats", None).await;
    let node = stats["nodes"]
        .as_object()
        .and_then(|nodes| nodes.values().next());
    assert!(node.expect("a node")["jobs_info"][&id]["last_execution_time"].is_i64());

    app.ok(&format!("DELETE {MONITORS}/{id}"), None).await;
    wait(&app, &one, "DELETED").await;
    assert_eq!(app.heard(), ["errors: 2"]);
}
