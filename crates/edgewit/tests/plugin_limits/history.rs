//! `plugins.index_state_management.history.*` (ADR 0461).

use edgewit::ism::history::Tidier;
use edgewit_core::ism::history::index_at;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    App, alone,
    policies::{run, tick},
};

const SETTINGS: &str = "plugins.index_state_management.history.";
const DAY: i64 = 86_400_000;

/// The settings `named` below the name that all of them share.
fn settings(named: &[(&str, Value)]) -> Value {
    let named = named.iter();
    named
        .map(|(name, value)| (format!("{SETTINGS}{name}"), value.clone()))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// One index gets a policy, which is a step of the history at `now`.
async fn step(app: &App, name: &str, now: i64) {
    let states = json!([{"name": "s", "actions": [], "transitions": []}]);
    let policy = json!({"policy": {"description": "d", "default_state": "s", "states": states}});
    let path = format!("PUT /_plugins/_ism/policies/{name}");
    app.ok(&path, Some(policy)).await;
    app.ok(&format!("PUT /{name}"), None).await;
    let path = format!("POST /_plugins/_ism/add/{name}");
    app.ok(&path, Some(json!({"policy_id": name}))).await;
    tick(app, now).await;
}

/// The indices of the history with their settings, by name.
async fn indices(app: &App) -> Vec<(String, Value)> {
    let path = "GET /.opendistro-ism-managed-index-history-*?expand_wildcards=all";
    let indices = app.ok(path, None).await;
    let indices = indices.as_object().expect("indices").clone();
    indices.into_iter().collect()
}

async fn names(app: &App) -> Vec<String> {
    let indices = indices(app).await.into_iter();
    indices.map(|(name, _)| name).collect()
}

async fn refresh(app: &App) {
    let path = "POST /.opendistro-ism-managed-index-history-*/_refresh?expand_wildcards=all";
    app.ok(path, None).await;
}

async fn tidy(app: &App, now: i64) {
    Tidier::default().tidy(&app.api, &app.engine, now).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_history_nothing_is_kept() {
    let app = alone(settings(&[("enabled", json!(false))])).await;
    let now = edgewit_core::search::now();
    step(&app, "one", now).await;
    assert_eq!(names(&app).await, [""; 0]);
    app.set(settings(&[("enabled", json!(true))])).await;
    step(&app, "two", now + 1000).await;
    assert_eq!(names(&app).await, [index_at(now)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_index_has_the_shards_that_the_settings_say_and_the_replicas_there_are_nodes_for() {
    let counts = [
        ("number_of_shards", json!(2)),
        ("number_of_replicas", json!(3)),
    ];
    let app = alone(settings(&counts)).await;
    step(&app, "one", edgewit_core::search::now()).await;
    let (_, index) = indices(&app).await.remove(0);
    let set = &index["settings"]["index"];
    let of = |name: &str| set[name].as_str().expect("a setting");
    let shown = ["number_of_shards", "number_of_replicas", "hidden"].map(of);
    assert_eq!(shown, ["2", "0", "true"]);
    assert_eq!(index["mappings"]["dynamic"], "strict");
}

/// `days` after its first step. The first index is `old`, the one that is made then `new`. The age that makes it roll over
/// is by the clock, so it is zero here.
#[rstest]
#[case::as_a_rule(&[], 1, &["old"])]
#[case::an_old_one(&[("max_age", json!("0ms"))], 1, &["old", "new"])]
#[case::one_with_enough_documents(&[("max_docs", json!(1))], 29, &["old", "new"])]
#[case::only_one_a_day(&[("max_docs", json!(1))], 0, &["old"])]
#[case::without_a_history(&[("max_docs", json!(1)), ("enabled", json!(false))], 29, &["old"])]
#[case::one_that_is_written_stays(&[], 31, &["old"])]
#[case::others_go(&[("max_docs", json!(1))], 31, &["new"])]
#[case::kept_as_long_as_asked(&[("max_docs", json!(1)), ("rollover_retention_period", json!("2d"))], 3, &["new"])]
#[case::without_a_history_all_go(&[("enabled", json!(false))], 31, &[])]
#[tokio::test(flavor = "multi_thread")]
async fn it_is_rolled_over_and_deleted(
    #[case] named: &[(&str, Value)],
    #[case] days: i64,
    #[case] expected: &[&str],
) {
    let app = alone(json!({})).await;
    let now = edgewit_core::search::now();
    step(&app, "one", now).await;
    if !named.is_empty() {
        app.set(settings(named)).await;
    }
    refresh(&app).await;
    let later = now + days * DAY;
    tidy(&app, later).await;
    let name = |which: &&str| index_at(if *which == "old" { now } else { later });
    let expected: Vec<String> = expected.iter().map(name).collect();
    assert_eq!(names(&app).await, expected);
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_rollover_the_new_index_is_written() {
    let app = alone(settings(&[("max_docs", json!(1))])).await;
    let now = edgewit_core::search::now();
    step(&app, "one", now).await;
    refresh(&app).await;
    tidy(&app, now + DAY).await;
    // The second step of the first index, and the first of the second one.
    step(&app, "two", now + DAY).await;
    refresh(&app).await;
    let count = |at| {
        let path = format!("GET /{}/_count", index_at(at));
        let app = &app;
        async move { app.ok(&path, None).await["count"].clone() }
    };
    assert_eq!([count(now).await, count(now + DAY).await], [1, 2]);
}

#[tokio::test(flavor = "multi_thread")]
async fn it_is_looked_at_as_often_as_asked() {
    let app = alone(settings(&[("max_docs", json!(1))])).await;
    let now = edgewit_core::search::now();
    let mut tidier = Tidier::default();
    tidier.tidy(&app.api, &app.engine, now).await;
    step(&app, "one", now).await;
    refresh(&app).await;
    let hours = |count: i64| now + count * (DAY / 24);
    for (hour, period, expected) in [
        (7, "8h", vec![index_at(now)]),
        (25, "26h", vec![index_at(now)]),
        (25, "25h", vec![index_at(now), index_at(hours(25))]),
    ] {
        app.set(settings(&[
            ("max_docs", json!(1)),
            ("rollover_check_period", json!(period)),
        ]))
        .await;
        tidier.tidy(&app.api, &app.engine, hours(hour)).await;
        assert_eq!(names(&app).await, expected, "{hour} {period}");
    }
}

/// As in OpenSearch, the setting is taken, and then no index can be made.
#[tokio::test(flavor = "multi_thread")]
async fn a_history_that_cannot_be_written_stops_no_policy() {
    let app = alone(settings(&[("number_of_shards", json!(0))])).await;
    app.ok("PUT /one", None).await;
    let states = json!([{"name": "s", "actions": [], "transitions": []}]);
    let policy = json!({"policy": {"description": "d", "default_state": "s", "states": states}});
    app.ok("PUT /_plugins/_ism/policies/one", Some(policy))
        .await;
    let added = json!({"policy_id": "one"});
    app.ok("POST /_plugins/_ism/add/one", Some(added)).await;
    let failures = run(&app, edgewit_core::search::now()).await;
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with("the history cannot be written: "),
        "{failures:?}"
    );
    let explained = app.ok("GET /_plugins/_ism/explain/one", None).await;
    assert_eq!(explained["one"]["state"]["name"], "s");
}
