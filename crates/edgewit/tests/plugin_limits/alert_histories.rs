//! `plugins.alerting.{alert,finding,comments}_history_*` and `plugins.alerting.alert_finding_*` (ADR 0463).

use edgewit::alerting::Tidier;
use edgewit_core::rolling::index_at;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    App,
    alerts::{create, logs, monitor, trigger},
    alone,
};

const SETTINGS: &str = "plugins.alerting.";
const DAY: i64 = 86_400_000;

const ALERTS: &str = ".opendistro-alerting-alert-history-";
const FINDINGS: &str = ".opensearch-alerting-finding-history-";
const COMMENTS: &str = ".opensearch-alerting-comments-history-";

fn settings(named: &[(&str, Value)]) -> Value {
    let named = named.iter();
    named
        .map(|(name, value)| (format!("{SETTINGS}{name}"), value.clone()))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// The indices of the history `prefix`, with a star at the one that is written.
async fn names(app: &App, prefix: &str) -> Vec<String> {
    let path = format!("GET /{prefix}*?expand_wildcards=all");
    let indices = app.ok(&path, None).await;
    let indices = indices.as_object().expect("indices").iter();
    let shown = indices.map(|(name, index)| {
        let is_written = index["aliases"].get(format!("{prefix}write")).is_some();
        format!("{name}{}", if is_written { "*" } else { "" })
    });
    shown.collect()
}

/// An alert that is over, with a comment.
async fn alarmed(app: &App) {
    logs(app).await;
    let id = create(app, monitor(&[trigger("a")])).await;
    let run = format!("POST /_plugins/_alerting/monitors/{id}/_execute");
    app.ok(&run, None).await;
    let alerts = format!("GET /_plugins/_alerting/monitors/alerts?monitorId={id}");
    let found = app.ok(&alerts, None).await;
    let alert = found["alerts"][0]["id"].as_str().expect("an alert");
    let path = format!("/_plugins/_alerting/comments/{alert}");
    let says = json!({"content": "on it"});
    let (status, _) = app.call(&format!("POST {path}"), Some(says)).await;
    assert_eq!(status, 201);
    let all = json!({"query": {"match_all": {}}});
    app.ok("POST /logs/_delete_by_query?refresh=true", Some(all))
        .await;
    app.ok(&run, None).await;
    let found = app.ok(&alerts, None).await;
    assert_eq!(found["alerts"][0]["state"], "COMPLETED", "{found}");
}

async fn refresh(app: &App, prefix: &str) {
    app.ok(&format!("POST /{prefix}*/_refresh"), None).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn alerts_and_comments_go_to_the_newest_index() {
    let app = alone(json!({})).await;
    let now = edgewit_core::search::now();
    alarmed(&app).await;
    for prefix in [ALERTS, COMMENTS] {
        let expected = format!("{}*", index_at(prefix, now));
        assert_eq!(names(&app, prefix).await, [expected]);
        refresh(&app, prefix).await;
    }
    app.set(settings(&[
        ("alert_history_max_docs", json!(1)),
        ("comments_history_max_docs", json!(1)),
    ]))
    .await;
    let later = now + DAY;
    Tidier::default().tidy(&app.api, &app.engine, later).await;
    // What is over now, and what is said now, goes to the new ones. The old ones are still found.
    alarmed(&app).await;
    for prefix in [ALERTS, COMMENTS] {
        let (old, new) = (index_at(prefix, now), index_at(prefix, later));
        assert_eq!(names(&app, prefix).await, [old.clone(), format!("{new}*")]);
        refresh(&app, prefix).await;
        for index in [old, new] {
            let count = app.ok(&format!("GET /{index}/_count"), None).await;
            assert_eq!(count["count"], 1, "{index}");
        }
    }
    let found = app
        .ok("GET /_plugins/_alerting/monitors/alerts", None)
        .await;
    assert_eq!(found["totalAlerts"], 2, "{found}");
}

/// A node of before has an index for each month, without an alias. It is written until the next day.
#[tokio::test(flavor = "multi_thread")]
async fn the_index_of_a_month_gets_the_alias_when_it_is_of_today() {
    let app = alone(json!({})).await;
    let index = index_at(ALERTS, edgewit_core::search::now());
    alarmed(&app).await;
    let alias = format!("DELETE /{index}/_alias/{ALERTS}write");
    app.ok(&alias, None).await;
    assert_eq!(names(&app, ALERTS).await, [index.as_str()]);
    alarmed(&app).await;
    assert_eq!(names(&app, ALERTS).await, [format!("{index}*")]);
    refresh(&app, ALERTS).await;
    let count = app.ok(&format!("GET /{index}/_count"), None).await;
    assert_eq!(count["count"], 2);
}

/// Each history is looked at `days` after its index was made, which has one document. `old` is that index, `new` the one
/// that is made then, and the star is at the one that is written. The age that makes it roll over is by the clock, so it is
/// zero here.
#[rstest]
#[case::as_a_rule(&[], 1, &["old*"])]
#[case::old_alerts(&[("alert_history_max_age", json!("0ms"))], 1, &["old", "new*"])]
#[case::enough_alerts(&[("alert_history_max_docs", json!(1))], 1, &["old", "new*"])]
#[case::too_few_alerts(&[("alert_history_max_docs", json!(2))], 1, &["old*"])]
#[case::alerts_are_not_kept(&[("alert_history_enabled", json!(false)), ("alert_history_max_docs", json!(1))], 1, &["old*"])]
#[case::one_that_is_written_stays(&[], 99, &["old*"])]
#[case::unless_none_are_kept(&[("alert_history_enabled", json!(false))], 61, &[])]
#[tokio::test(flavor = "multi_thread")]
async fn alerts_are_rolled_over_and_deleted(
    #[case] named: &[(&str, Value)],
    #[case] days: i64,
    #[case] expected: &[&str],
) {
    check(ALERTS, named, days, expected).await;
}

#[rstest]
#[case::as_a_rule(FINDINGS, &[], &["old*"])]
#[case::old_findings(FINDINGS, &[("finding_history_max_age", json!("0ms"))], &["old", "new*"])]
#[case::enough_findings(FINDINGS, &[("alert_finding_max_docs", json!(1))], &["old", "new*"])]
#[case::findings_are_not_rolled_over(FINDINGS, &[("alert_finding_enabled", json!(false)), ("alert_finding_max_docs", json!(1))], &["old*"])]
#[case::findings_go(FINDINGS, &[("alert_finding_enabled", json!(false)), ("finding_history_retention_period", json!("1d"))], &[])]
#[case::old_comments(COMMENTS, &[("comments_history_max_age", json!("0ms"))], &["old", "new*"])]
#[case::enough_comments(COMMENTS, &[("comments_history_max_docs", json!(1))], &["old", "new*"])]
#[tokio::test(flavor = "multi_thread")]
async fn so_are_findings_and_comments(
    #[case] prefix: &str,
    #[case] named: &[(&str, Value)],
    #[case] expected: &[&str],
) {
    check(prefix, named, 2, expected).await;
}

async fn check(prefix: &str, named: &[(&str, Value)], days: i64, expected: &[&str]) {
    let app = alone(json!({})).await;
    let now = edgewit_core::search::now();
    let old = index_at(prefix, now);
    let made = json!({"aliases": {format!("{prefix}write"): {}}});
    app.ok(&format!("PUT /{old}"), Some(made)).await;
    let path = format!("PUT /{old}/_doc/1?refresh=true");
    app.ok(&path, Some(json!({"id": "1"}))).await;
    if !named.is_empty() {
        app.set(settings(named)).await;
    }
    let later = now + days * DAY;
    Tidier::default().tidy(&app.api, &app.engine, later).await;
    let new = index_at(prefix, later);
    let expected = expected
        .iter()
        .map(|name| name.replace("old", &old).replace("new", &new));
    assert_eq!(names(&app, prefix).await, expected.collect::<Vec<String>>());
}

#[tokio::test(flavor = "multi_thread")]
async fn each_history_is_looked_at_as_often_as_asked() {
    let every = [
        ("alert_history_rollover_period", json!("26h")),
        ("alert_finding_rollover_period", json!("25h")),
        ("comments_history_rollover_period", json!("24h")),
        ("alert_history_max_docs", json!(1)),
        ("alert_finding_max_docs", json!(1)),
        ("comments_history_max_docs", json!(1)),
    ];
    let app = alone(settings(&every)).await;
    let now = edgewit_core::search::now();
    let mut tidier = Tidier::default();
    tidier.tidy(&app.api, &app.engine, now).await;
    for prefix in [ALERTS, FINDINGS, COMMENTS] {
        let old = index_at(prefix, now);
        let made = json!({"aliases": {format!("{prefix}write"): {}}});
        app.ok(&format!("PUT /{old}"), Some(made)).await;
        let path = format!("PUT /{old}/_doc/1?refresh=true");
        app.ok(&path, Some(json!({"id": "1"}))).await;
    }
    for (hours, expected) in [
        (23, [1, 1, 1]),
        (24, [1, 1, 2]),
        (25, [1, 2, 2]),
        (26, [2, 2, 2]),
    ] {
        let later = now + hours * (DAY / 24);
        tidier.tidy(&app.api, &app.engine, later).await;
        let mut counts = [0; 3];
        for (count, prefix) in counts.iter_mut().zip([ALERTS, FINDINGS, COMMENTS]) {
            *count = names(&app, prefix).await.len();
        }
        assert_eq!(counts, expected, "after {hours} hours");
    }
}
