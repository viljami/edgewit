//! Experiments that run on their own, and the counts.

use std::time::Duration;

use axum::http::StatusCode;
use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::setup::{API, App, app};

const ALL: &str = r#"{"query":{"match_all":{}}}"#;

/// The shop and an experiment in it.
#[fixture]
async fn ran(#[future(awt)] app: App) -> (App, String) {
    let configurations = [app.configuration(ALL).await, app.configuration(ALL).await];
    let experiment = json!({
        "type": "PAIRWISE_COMPARISON", "size": 2, "querySetId": app.set(&["hat"]).await,
        "searchConfigurationList": configurations,
    });
    let id = app.put("experiments", experiment).await;
    app.done(&format!("experiments/{id}")).await;
    (app, id)
}

async fn scheduled(app: &App, id: &str, cron: &str) -> (StatusCode, Value) {
    let body = json!({"experimentId": id, "cronExpression": cron});
    let path = format!("POST {API}/experiments/schedule");
    app.call(&path, Some(body)).await
}

#[rstest]
#[tokio::test]
async fn an_experiment_has_a_schedule_until_that_is_deleted(#[future(awt)] ran: (App, String)) {
    let (app, id) = ran;
    let (status, answer) = scheduled(&app, &id, "0 3 * * *").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer, json!({"job_id": id, "job_result": "CREATED"}));
    let (_, answer) = scheduled(&app, &id, "0 4 * * *").await;
    assert_eq!(answer["job_result"], "UPDATED");
    let path = format!("experiments/schedule/{id}");
    let schedule = &app.done(&path).await["schedule"];
    let expected = json!({"cron": {"expression": "0 4 * * *", "timezone": "UTC"}});
    assert_eq!(schedule, &expected);
    let experiment = app.done(&format!("experiments/{id}")).await;
    assert_eq!(experiment["isScheduled"], true);
    assert_eq!(experiment["scheduledExperimentJobId"], id);
    let all = app
        .ok(&format!("GET {API}/experiments/schedule"), None)
        .await;
    assert_eq!(all["hits"]["total"]["value"], 1);
    let answer = app.ok(&format!("DELETE {API}/{path}"), None).await;
    assert_eq!(answer["result"], "deleted");
    let experiment = app.done(&format!("experiments/{id}")).await;
    assert_eq!(experiment["isScheduled"], false);
    let (status, _) = app.call(&format!("GET {API}/{path}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = app.call(&format!("DELETE {API}/{path}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[rstest]
#[tokio::test]
async fn with_an_experiment_goes_its_schedule(#[future(awt)] ran: (App, String)) {
    let (app, id) = ran;
    scheduled(&app, &id, "0 3 * * *").await;
    app.ok(&format!("DELETE {API}/experiments/{id}"), None)
        .await;
    let path = format!("GET {API}/experiments/schedule/{id}");
    assert_eq!(app.call(&path, None).await.0, StatusCode::NOT_FOUND);
}

#[rstest]
#[case::nothing("", "cron expression cannot be null or empty")]
#[case::words(
    "every day",
    "failed to parse cron expression. For more information check out https://en.wikipedia.org/wiki/Cron. For example, \"12 * * * *\""
)]
#[case::never("0 0 30 2 *", "The cron expression names no time to come.")]
#[case::too_often(
    "* * * * *",
    "The interval between scheduled experiment runs is too short."
)]
#[tokio::test]
async fn a_schedule_that_cannot_be_used(
    #[future(awt)] ran: (App, String),
    #[case] cron: &str,
    #[case] why: &str,
) {
    let (app, id) = ran;
    let least = "plugins.search_relevance.scheduled_experiments_minimum_interval";
    let settings = json!({"transient": {least: "10m"}});
    app.ok("PUT /_cluster/settings", Some(settings)).await;
    let (status, answer) = scheduled(&app, &id, cron).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(answer["error"]["reason"], why);
}

#[rstest]
#[tokio::test]
async fn a_schedule_needs_an_experiment(#[future(awt)] app: App) {
    let (status, _) = scheduled(&app, "nope", "0 3 * * *").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, answer) = scheduled(&app, "", "0 3 * * *").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["error"]["reason"],
        "Invalid or missing experiment Id"
    );
}

#[rstest]
#[tokio::test]
async fn schedules_can_be_turned_off(#[future(awt)] ran: (App, String)) {
    let (app, id) = ran;
    let name = "plugins.search_relevance.scheduled_experiments_enabled";
    app.ok(
        "PUT /_cluster/settings",
        Some(json!({"transient": {name: false}})),
    )
    .await;
    let (status, answer) = scheduled(&app, &id, "0 3 * * *").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(answer, "Scheduled experiments is disabled");
}

/// Waits for the start of the next minute, the smallest unit of cron.
#[rstest]
#[tokio::test]
async fn an_experiment_runs_when_its_time_has_come(#[future(awt)] ran: (App, String)) {
    let (app, id) = ran;
    scheduled(&app, &id, "* * * * *").await;
    let history = "POST /.search-relevance-scheduled-experiment-history/_search";
    let mut last = Value::Null;
    for _ in 0..700 {
        let (_, found) = app.call(history, None).await;
        last = found["hits"]["hits"][0]["_source"].clone();
        if last["status"] == "COMPLETED" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(last["status"], "COMPLETED", "{last}");
    assert_eq!(last["experimentId"], id);
    let metrics = &last["results"][0]["metrics"][0];
    assert_eq!(metrics, &json!({"metric": "jaccard", "value": 1.0}));
}

#[rstest]
#[tokio::test]
async fn what_was_done_is_counted(#[future(awt)] ran: (App, String)) {
    let (app, _) = ran;
    let stats = app.ok(&format!("GET {API}/stats"), None).await;
    let experiments = &stats["all_nodes"]["experiments"];
    assert_eq!(experiments["experiment_executions"], 1);
    assert_eq!(experiments["experiment_pairwise_comparison_executions"], 1);
    assert_eq!(experiments["experiment_hybrid_optimizer_executions"], 0);
    assert_eq!(stats["info"], json!({"cluster_version": "3.10.1"}));
    assert_eq!(stats["nodes"]["edgewit"], stats["all_nodes"]);
    let path = "stats/experiment_executions?flat_stat_paths=true&include_individual_nodes=false&include_info=false";
    let stats = app.ok(&format!("GET {API}/{path}"), None).await;
    let expected = json!({
        "_nodes": {"total": 1, "successful": 1, "failed": 0}, "cluster_name": stats["cluster_name"],
        "all_nodes": {"experiments.experiment_executions": 1},
    });
    assert_eq!(stats, expected);
    let path = "edgewit/stats/experiment_executions?include_metadata=true";
    let stats = app.ok(&format!("GET {API}/{path}"), None).await;
    let count = &stats["all_nodes"]["experiments"]["experiment_executions"];
    assert_eq!(count["value"], 1);
    assert_eq!(count["stat_type"], "timestamped_event_counter");
    let stats = app.ok(&format!("GET {API}/another/stats"), None).await;
    assert_eq!(stats["_nodes"]["total"], 0);
    assert_eq!(stats["nodes"], json!({}));
}

#[rstest]
#[tokio::test]
async fn counts_that_there_are_not(#[future(awt)] app: App) {
    let (status, answer) = app.call(&format!("GET {API}/stats/nope"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let why = "request [/_plugins/_search_relevance/stats/nope] contains unrecognized stat: [nope]";
    assert_eq!(answer["error"]["reason"], why);
    let off = json!({"transient": {"plugins.search_relevance.stats_enabled": false}});
    app.ok("PUT /_cluster/settings", Some(off)).await;
    let (status, answer) = app.call(&format!("GET {API}/stats"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(answer, "Search Relevance Workbench stats is disabled");
    let (status, _) = app.call(&format!("POST {API}/stats"), None).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}
