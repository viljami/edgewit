//! Monitors that look at the state of clusters.

use super::*;

const LOCAL: &str = "edgewit";

fn over_clusters(clusters: &[&str], condition: &str) -> Monitor {
    let trigger = json!({"query_level_trigger": {"id": "t1", "name": "bad", "severity": "1",
        "condition": {"script": {"source": condition}}, "actions": [action("{{ctx.results.0.west.status}}", &json!({}))]}});
    let monitor = json!({
        "name": "clusters",
        "monitor_type": "cluster_metrics_monitor",
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"uri": {"path": "_cluster/health", "clusters": clusters}}],
        "triggers": [trigger],
    });
    Monitor::parse(&monitor, NOW, &mut String::new).unwrap()
}

fn answers() -> Value {
    json!({"west": {"status": "red"}, "edgewit": {"status": "green"}, "east": {"status": "red"}})
}

/// What a run says about the clusters, and the clusters of its alert.
fn judged(found: &Found<'_>) -> (Value, Option<Vec<String>>, Outcome) {
    let outcome = judge(found, &[]);
    let mut shown = found.answer(std::slice::from_ref(&outcome));
    let clusters = outcome.alerts.first().map(|alert| alert.clusters.clone());
    (shown["trigger_results"]["t1"].take(), clusters, outcome)
}

const NAMES: &[&str] = &["west", "edgewit", "east"];

/// The clusters whose names an expectation lists.
fn named(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

#[rstest]
#[case::by_name("ctx.results[0].containsKey('west')", &["west"])]
#[case::by_state(
    "for (cluster in ctx.results[0].values()) { if (cluster.status == 'red') { return true } } return false",
    &["east", "west"]
)]
#[case::all("return true", &["east", "edgewit", "west"])]
fn each_cluster_is_asked_about_alone(#[case] condition: &str, #[case] fired: &[&str]) {
    let monitor = over_clusters(NAMES, condition);
    let found = Found {
        scripts: Scripts::default(),
        cluster: Some(LOCAL),
        ..found(&monitor, Ok(answers()))
    };
    let (shown, clusters, outcome) = judged(&found);
    let results: Vec<Value> = fired
        .iter()
        .map(|name| json!({*name: {"triggered": true}}))
        .collect();
    assert_eq!(shown["triggered"], json!(true));
    assert_eq!(shown["cluster_results"], json!(results));
    assert_eq!(shown.get("ppl_query_results"), None);
    assert_eq!(clusters, Some(named(fired)));
    // The message sees them all.
    assert_eq!(outcome.messages[0].text, "red");
}

#[test]
fn no_cluster_no_alert() {
    let monitor = over_clusters(NAMES, "ctx.results[0].size() > 1");
    let found = Found {
        scripts: Scripts::default(),
        cluster: Some(LOCAL),
        ..found(&monitor, Ok(answers()))
    };
    let (shown, clusters, _) = judged(&found);
    assert_eq!(shown["triggered"], json!(false));
    assert_eq!(shown["cluster_results"], json!([]));
    assert_eq!(clusters, None);
}

#[rstest]
#[case::without_names(&[], json!({"status": "green"}), &["edgewit"])]
#[case::by_its_name(&["edgewit"], json!({"edgewit": {"status": "green"}}), &["edgewit"])]
fn the_own_cluster_has_its_name(
    #[case] clusters: &[&str],
    #[case] answer: Value,
    #[case] fired: &[&str],
) {
    let monitor = over_clusters(clusters, "return true");
    let found = Found {
        scripts: Scripts::default(),
        cluster: Some(LOCAL),
        ..found(&monitor, Ok(answer))
    };
    let (shown, clusters, _) = judged(&found);
    assert_eq!(
        shown["cluster_results"],
        json!([{"edgewit": {"triggered": true}}])
    );
    assert_eq!(clusters, Some(named(fired)));
}

#[test]
fn while_others_are_off_nobody_names_a_cluster() {
    let monitor = over_clusters(NAMES, "ctx.results[0].status == 'green'");
    let (shown, clusters, _) = judged(&found(&monitor, Ok(json!({"status": "green"}))));
    assert_eq!(shown["triggered"], json!(true));
    assert_eq!(shown.get("cluster_results"), None);
    assert_eq!(shown["ppl_query_results"], json!([]));
    assert_eq!(clusters, Some(Vec::new()));
}

#[test]
fn a_cluster_without_an_answer_makes_an_alert_but_no_message() {
    let monitor = over_clusters(NAMES, "return true");
    let found = Found {
        scripts: Scripts::default(),
        cluster: Some(LOCAL),
        ..found(&monitor, Err("no such remote cluster: [west]".into()))
    };
    let (shown, clusters, outcome) = judged(&found);
    assert_eq!(shown["triggered"], json!(false));
    assert_eq!(shown["cluster_results"], json!([]));
    assert_eq!(clusters, Some(Vec::new()));
    assert_eq!(outcome.alerts[0].state, State::Error);
    assert!(outcome.messages.is_empty());
}

#[test]
fn a_condition_that_fails_in_one_cluster_fails_the_trigger() {
    let monitor = over_clusters(NAMES, "ctx.results[0].west.count > 1");
    let found = Found {
        scripts: Scripts::default(),
        cluster: Some(LOCAL),
        ..found(&monitor, Ok(answers()))
    };
    let (shown, clusters, _) = judged(&found);
    assert_eq!(shown["error"], json!("runtime error"));
    assert_eq!(shown["cluster_results"], json!([]));
    assert_eq!(clusters, Some(Vec::new()));
}

#[test]
fn an_alert_that_goes_on_has_the_clusters_of_now() {
    let monitor = over_clusters(NAMES, "ctx.results[0].containsKey('west')");
    let found = Found {
        scripts: Scripts::default(),
        cluster: Some(LOCAL),
        ..found(&monitor, Ok(answers()))
    };
    let mut before = open(State::Active, None);
    before.clusters = named(&["east"]);
    let after = judge(&found, &[before.clone()]);
    assert_eq!(after.alerts[0].clusters, named(&["west"]));

    let monitor = over_clusters(NAMES, "return false");
    let found = Found {
        scripts: Scripts::default(),
        monitor: &monitor,
        ..found
    };
    let over = judge(&found, &[before]);
    assert_eq!(over.alerts[0].state, State::Completed);
    assert_eq!(over.alerts[0].clusters, named(&["east"]));
}
