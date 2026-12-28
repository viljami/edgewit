//! Whose searches a user sees in query insights, as `filter_by_mode` says (ADR 0453).

use rstest::rstest;
use serde_json::{Value, json};

use super::teams::Teams;

const TOP: &str = "GET /_insights/top_queries";
const FINISHED: &str = "GET /_insights/live_queries?use_finished_cache=true";

/// Those who searched for what `list` of the answer to `request` shows `user`.
async fn seen(teams: &Teams, user: &str, request: &str, list: &str) -> Vec<String> {
    let shown = teams.ok(user, request, None).await;
    let records = shown[list].as_array().expect("a list").iter();
    let names = records.filter_map(|record| record["username"].as_str());
    let mut names: Vec<String> = names.map(str::to_owned).collect();
    names.sort_unstable();
    names.dedup();
    names
}

#[rstest]
#[case::nothing_set("none", "ann", &["abe", "ann", "bob", "zoe"])]
#[case::own("username", "ann", &["ann"])]
#[case::own_without_roles("USERNAME", "zoe", &["zoe"])]
#[case::team("backend_roles", "ann", &["abe", "ann"])]
#[case::both_teams("backend_roles", "abe", &["abe", "ann", "bob"])]
#[case::no_team("backend_roles", "zoe", &[])]
#[case::administrator("username", "admin", &["abe", "ann", "bob", "zoe"])]
#[tokio::test]
async fn a_user_sees_the_searches_of(
    #[case] mode: &str,
    #[case] user: &str,
    #[case] expected: &[&str],
) {
    let teams = Teams::start().await;
    let settings: Value = json!({"persistent": {
        "search.insights.top_queries.filter_by_mode": mode,
        "search.insights.top_queries.latency.top_n_size": 100,
    }});
    teams
        .ok("admin", "PUT /_cluster/settings", Some(settings))
        .await;
    teams.ok("admin", FINISHED, None).await;
    for searcher in ["ann", "abe", "bob", "zoe"] {
        teams.ok(searcher, "POST /logs/_search", None).await;
    }

    assert_eq!(seen(&teams, user, TOP, "top_queries").await, expected);
    let finished = seen(&teams, user, FINISHED, "finished_queries").await;
    assert_eq!(finished, expected);
}
