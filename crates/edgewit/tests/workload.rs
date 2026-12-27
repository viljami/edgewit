//! Workload management on one node (ADR 0410). The answers are those of OpenSearch 3.10.1 with its workload management
//! plugin, which its default distribution does not have.

mod common;
#[path = "common/slow.rs"]
mod slow;

use axum::http::{Method, StatusCode};
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

const GROUPS: &str = "/_wlm/workload_group";

async fn set(server: &AppServer, name: &str, value: Value) {
    let body = json!({"persistent": {name: value}});
    let set = server.put("/_cluster/settings").json(&body).await;
    set.assert_status_ok();
}

/// A node whose groups are turned on.
async fn enabled() -> AppServer {
    let server = server();
    set(&server, "wlm.workload_group.mode", json!("enabled")).await;
    server
}

/// Makes the group `name` with `fields`: its id.
async fn group(server: &AppServer, name: &str, fields: Value) -> String {
    let mut body =
        json!({"name": name, "resiliency_mode": "enforced", "resource_limits": {"cpu": 0.1}});
    for (key, value) in fields.as_object().expect("an object") {
        body[key] = value.clone();
    }
    let made = server.put(GROUPS).json(&body).await;
    made.assert_status_ok();
    let id = made.json::<Value>()["_id"].as_str().map(str::to_owned);
    id.expect("an id")
}

fn error(answer: &Value) -> (&Value, &str) {
    let error = &answer["error"];
    (&error["type"], error["reason"].as_str().unwrap_or_default())
}

#[tokio::test]
async fn a_group_is_made_changed_shown_and_removed() {
    let server = enabled().await;
    let body = json!({"name": "a", "resiliency_mode": "enforced", "resource_limits": {"cpu": 0.1}});
    let mut made = server.post(GROUPS).json(&body).await.json::<Value>();
    let (id, at) = (made["_id"].take(), made["updated_at"].take());
    assert!(id.is_string() && at.is_i64());
    let shown = json!({
        "_id": null, "name": "a", "resiliency_mode": "enforced", "resource_limits": {"cpu": 0.1}, "settings": {},
        "updated_at": null,
    });
    assert_eq!(made, shown);

    let path = &format!("{GROUPS}/a");
    let changed = server.post(path).json(&json!({"resiliency_mode": "soft"}));
    let changed = changed.await.json::<Value>();
    assert_eq!(
        (&changed["_id"], &changed["resiliency_mode"]),
        (&id, &json!("soft"))
    );
    for path in [GROUPS, path] {
        let shown = server.get(path).await.json::<Value>();
        assert_eq!(shown, json!({"workload_groups": [changed]}));
    }
    let deleted = server.delete(&format!("{path}?timeout=1s")).await;
    assert_eq!(deleted.json::<Value>(), json!({"acknowledged": true}));
    let none = server.get(GROUPS).await.json::<Value>();
    assert_eq!(none, json!({"workload_groups": []}));
}

#[rstest]
#[case::create(Method::PUT, GROUPS, "create_workload_group")]
#[case::update(Method::PUT, "/_wlm/workload_group/a", "update_workload_group")]
#[case::delete(Method::DELETE, "/_wlm/workload_group/a", "delete_workload_group")]
#[tokio::test]
async fn groups_change_only_while_they_are_turned_on(
    server: AppServer,
    #[case] method: Method,
    #[case] path: &str,
    #[case] what: &str,
) {
    let refused = server.method(method, path).await;
    refused.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    let reason = format!(
        "Cannot {what} because workload management mode is disabled or monitor_only.To enable this feature, set \
         [wlm.workload_group.mode] to 'enabled' in cluster settings."
    );
    let expected = (&json!("illegal_state_exception"), reason.as_str());
    assert_eq!(error(&refused.json::<Value>()), expected);
}

#[rstest]
#[case::no_body(
    Method::PUT,
    GROUPS,
    "",
    400,
    "parse_exception",
    "request body is required"
)]
#[case::blank_body(
    Method::PUT,
    "/_wlm/workload_group/a",
    " ",
    400,
    "parse_exception",
    "request body is required"
)]
#[case::unreadable(
    Method::PUT,
    GROUPS,
    "{x",
    400,
    "json_parse_exception",
    "key must be a string at line 1 column 2"
)]
#[case::taken(
    Method::PUT,
    GROUPS,
    r#"{"name":"a","resiliency_mode":"soft","resource_limits":{"cpu":0.1}}"#,
    400,
    "illegal_argument_exception",
    "WorkloadGroup with name a already exists. Not creating a new one."
)]
#[case::unknown(
    Method::PUT,
    "/_wlm/workload_group/b",
    "{}",
    404,
    "resource_not_found_exception",
    "No WorkloadGroup exists with the provided name: b"
)]
#[case::show_unknown(
    Method::GET,
    "/_wlm/workload_group/b",
    "",
    404,
    "resource_not_found_exception",
    "No WorkloadGroup exists with the provided name: b"
)]
#[case::delete_unknown(
    Method::DELETE,
    "/_wlm/workload_group/b",
    "",
    404,
    "resource_not_found_exception",
    "No WorkloadGroup exists with the provided name: b"
)]
#[case::no_time(
    Method::DELETE,
    "/_wlm/workload_group/a?timeout=z",
    "",
    400,
    "illegal_argument_exception",
    "failed to parse setting [timeout] with value [z] as a time value: unit is missing or unrecognized"
)]
#[case::parameter(
    Method::GET,
    "/_wlm/stats?timeout=1s",
    "",
    400,
    "illegal_argument_exception",
    "request [/_wlm/stats] contains unrecognized parameter: [timeout]"
)]
#[case::page(
    Method::GET,
    "/_wlm/stats?size=0",
    "",
    400,
    "parse_exception",
    "Invalid value for 'size'. Allowed range: 1 to 100"
)]
#[case::columns(
    Method::GET,
    "/_list/wlm_stats?h=NODE_ID&s=NODE_ID",
    "",
    400,
    "illegal_argument_exception",
    "request [/_list/wlm_stats] contains unrecognized parameters: [h], [s]"
)]
#[tokio::test]
async fn a_request_that_cannot_be_is_refused(
    #[case] method: Method,
    #[case] path: &str,
    #[case] body: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let server = enabled().await;
    group(&server, "a", json!({})).await;
    let refused = server.method(method, path).text(body).await;
    assert_eq!(refused.status_code().as_u16(), status);
    assert_eq!(error(&refused.json::<Value>()), (&json!(kind), reason));
}

#[tokio::test]
async fn there_are_as_many_groups_as_the_setting_says() {
    let server = enabled().await;
    set(&server, "node.workload_group.max_count", json!(1)).await;
    group(&server, "a", json!({})).await;
    let body = json!({"name": "b", "resiliency_mode": "soft", "resource_limits": {"cpu": 0.1}});
    let refused = server.put(GROUPS).json(&body).await;
    refused.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    let reason = "Can't create more than 1 WorkloadGroups in the system.";
    let expected = (&json!("illegal_state_exception"), reason);
    assert_eq!(error(&refused.json::<Value>()), expected);
}

#[rstest]
#[case::mode("mode", json!("on"), "on is an invalid WlmMode")]
#[case::interval(
    "enforcement_interval",
    json!(999),
    "Failed to parse value [999] for setting [wlm.workload_group.enforcement_interval] must be >= 1000"
)]
#[case::streak(
    "duress_streak",
    json!(2),
    "Failed to parse value [2] for setting [wlm.workload_group.duress_streak] must be >= 3"
)]
#[case::threshold(
    "node.cpu_rejection_threshold",
    json!(0.95),
    "wlm.workload_group.node.cpu_rejection_threshold value cannot be greater than 0.9 as it can result in a node drop"
)]
#[case::text(
    "node.memory_rejection_threshold",
    json!("x"),
    "Failed to parse value [x] for setting [wlm.workload_group.node.memory_rejection_threshold]"
)]
#[case::order(
    "node.memory_cancellation_threshold",
    json!(0.5),
    "wlm.workload_group.node.memory_cancellation_threshold value should not be less than \
     wlm.workload_group.node.memory_rejection_threshold"
)]
#[tokio::test]
async fn a_setting_that_cannot_be_is_refused(
    server: AppServer,
    #[case] name: &str,
    #[case] value: Value,
    #[case] reason: &str,
) {
    let body = json!({"transient": {format!("wlm.workload_group.{name}"): value}});
    let refused = server.put("/_cluster/settings").json(&body).await;
    refused.assert_status_bad_request();
    assert_eq!(error(&refused.json::<Value>()).1, reason);
}

/// The counts of `id` on the one node.
async fn counts(server: &AppServer, id: &str) -> Value {
    let stats = server.get(&format!("/_wlm/_local/stats/{id}")).await;
    let stats = stats.json::<Value>();
    let nodes = stats.as_object().expect("an object").values();
    let mut found = nodes.filter_map(|node| node["workload_groups"].get(id));
    found.next().cloned().expect("the group")
}

/// An index `w` of three documents with `n` = their number, and a group with `fields`: its id.
async fn searched(server: &AppServer, fields: Value) -> String {
    let settings = json!({"settings": {"number_of_shards": 1}});
    server.put("/w").json(&settings).await.assert_status_ok();
    for n in 0..3 {
        let path = format!("/w/_doc/{n}?refresh=true");
        let written = server.put(&path).json(&json!({"n": n})).await;
        written.assert_status(StatusCode::CREATED);
    }
    group(server, "g", fields).await
}

/// One for the search as a whole, and one for the part of each node.
#[rstest]
#[case::search("/w/_search", "{}", 2)]
#[case::count("/w/_count", "{}", 2)]
#[case::several("/_msearch", "{\"index\":\"w\"}\n{}\n{\"index\":\"w\"}\n{}\n", 2)]
#[case::sql("/_plugins/_sql", r#"{"query":"SELECT n FROM w"}"#, 2)]
#[case::no_index("/x/_search", "{}", 2)]
#[case::unreadable("/w/_search", "{", 0)]
#[tokio::test]
async fn the_searches_of_a_group_are_counted(
    #[case] path: &str,
    #[case] body: &str,
    #[case] completions: u64,
) {
    let server = enabled().await;
    let id = searched(&server, json!({})).await;
    let request = server.post(path).content_type("application/json");
    request
        .add_header("workloadGroupId", &id)
        .bytes(body.to_owned().into())
        .await;
    let counted = counts(&server, &id).await;
    assert_eq!(counted["total_completions"], completions, "{counted}");
    let others = counts(&server, "DEFAULT_WORKLOAD_GROUP").await;
    assert_eq!(others["total_completions"], 0);
}

#[tokio::test]
async fn the_pages_of_a_scroll_count() {
    let server = enabled().await;
    let id = searched(&server, json!({})).await;
    let first = server
        .post("/w/_search?scroll=1m")
        .json(&json!({"size": 1}));
    let first = first.add_header("WorkloadGroupId", &id).await;
    let scroll = first.json::<Value>()["_scroll_id"].take();
    let next = server
        .post("/_search/scroll")
        .json(&json!({"scroll_id": scroll}));
    next.add_header("workloadGroupId", &id)
        .await
        .assert_status_ok();
    assert_eq!(counts(&server, &id).await["total_completions"], 4);
}

#[tokio::test]
async fn a_search_of_no_known_group_counts_as_one_without() {
    let server = enabled().await;
    searched(&server, json!({})).await;
    let search = server.post("/w/_search").add_header("workloadGroupId", "x");
    search.await.assert_status_ok();
    server.post("/w/_search").await.assert_status_ok();
    let others = counts(&server, "DEFAULT_WORKLOAD_GROUP").await;
    assert_eq!(others["total_completions"], 4);
}

#[tokio::test]
async fn the_settings_of_a_group_hold_for_its_searches() {
    let server = enabled().await;
    let id = searched(&server, json!({"settings": {"search.max_buckets": 2}})).await;
    let terms = json!({"size": 0, "aggs": {"a": {"terms": {"field": "n"}}}});
    let search = |id: &str| {
        server
            .post("/w/_search")
            .json(&terms)
            .add_header("workloadGroupId", id)
    };
    search("x").await.assert_status_ok();
    let refused = search(&id).await;
    refused.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    let cause = &refused.json::<Value>()["error"]["caused_by"];
    assert_eq!(
        (&cause["type"], &cause["max_buckets"]),
        (&json!("too_many_buckets_exception"), &json!(2))
    );
}

/// The search takes much longer than its group allows.
#[tokio::test]
async fn a_search_past_the_time_of_its_group_fails() {
    let server = enabled().await;
    let documents = server
        .post("/slow/_bulk?refresh=true")
        .content_type("application/x-ndjson");
    let written = documents.bytes(slow::documents().into()).await;
    written.assert_status_ok();
    let settings = json!({"settings": {"search.cancel_after_time_interval": "50ms"}});
    let id = group(&server, "g", settings).await;
    let long = slow::search(&json!({}));
    let send = |path: &str, body: String| {
        let request = server.post(path).content_type("application/x-ndjson");
        request
            .add_header("workloadGroupId", &id)
            .bytes(body.into())
    };
    let cancelled = send("/slow/_search", long.clone()).await;
    cancelled.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    let cancelled = cancelled.json::<Value>();
    let several = format!("{{\"index\":\"slow\"}}\n{long}\n");
    let several = send("/_msearch", several).await.json::<Value>();
    let expired = "cancelled task with reason: Cancellation timeout of 50ms is expired";
    for error in [&cancelled["error"], &several["responses"][0]["error"]] {
        assert_eq!(error["root_cause"][0]["reason"], expired, "{error}");
    }
}

#[tokio::test]
async fn the_counts_show_as_a_table_in_pages() {
    let server = enabled().await;
    let id = searched(&server, json!({})).await;
    let search = server.post("/w/_search").add_header("workloadGroupId", &id);
    search.await.assert_status_ok();
    let path = format!("/_list/wlm_stats/_local/stats/{id}?v");
    let table = server.get(&path).await.text();
    let lines: Vec<Vec<&str>> = table
        .lines()
        .map(|line| line.split('|').map(str::trim).collect())
        .collect();
    let head = "NODE_ID|WORKLOAD_GROUP_ID|TOTAL_COMPLETIONS|TOTAL_REJECTIONS|TOTAL_CANCELLATIONS|TOTAL_THROTTLED|\
                TOTAL_WOULD_THROTTLE|CPU_USAGE|MEMORY_USAGE";
    assert_eq!(lines[0], head.split('|').collect::<Vec<_>>());
    assert_eq!(lines[1][1..7], [&id, "2", "0", "0", "0", "0"]);
    let last = "No more pages available|-|-|-|-|-|-|-|-";
    assert_eq!(lines[2..], [last.split('|').collect::<Vec<_>>()]);

    let mut groups = Vec::new();
    let mut path = "/_list/wlm_stats?size=1&format=json".to_owned();
    let last = loop {
        let page = server.get(&path).await.json::<Value>();
        let Some(token) = page["next_token"].as_str() else {
            break page;
        };
        let token = token.replace('=', "%3D");
        path = format!("/_list/wlm_stats?size=1&format=json&next_token={token}");
        groups.push(page["wlm_stats"][0]["WORKLOAD_GROUP_ID"].clone());
    };
    groups.push(last[0]["WORKLOAD_GROUP_ID"].clone());
    assert_eq!(last[1]["NODE_ID"], "No more pages available");
    groups.sort_by_key(Value::to_string);
    let mut expected = [json!("DEFAULT_WORKLOAD_GROUP"), json!(id)];
    expected.sort_by_key(Value::to_string);
    assert_eq!(groups, expected);

    let refused = server.get("/_list/wlm_stats?next_token=eA==").await;
    refused.assert_status_bad_request();
    let expected = json!({
        "error": "Pagination state has changed (e.g., new workload groups added or removed). Please restart pagination \
                  from the beginning by omitting the 'next_token' parameter.",
        "details": "Invalid pagination token format",
    });
    assert_eq!(refused.json::<Value>(), expected);
    let nobody = server.get("/_list/wlm_stats/nobody/stats").await.text();
    assert_eq!(
        nobody,
        format!("No more pages available{}\n", " -".repeat(16))
    );
    let nobody = server.get("/_list/wlm_stats/stats/nobody").await.text();
    assert_eq!(
        nobody,
        format!("No more pages available{}\n", " -".repeat(16))
    );
}

#[tokio::test]
async fn nodes_and_groups_are_selected() {
    let server = enabled().await;
    let id = group(&server, "a", json!({})).await;
    let stats = |path: String| {
        let answer = server.get(&path);
        async move { answer.await.json::<Value>() }
    };
    let all = stats("/_wlm/stats".to_owned()).await;
    assert_eq!(
        all["_nodes"],
        json!({"total": 1, "successful": 1, "failed": 0})
    );
    assert_eq!(stats("/_wlm/_all/stats".to_owned()).await, all);
    assert_eq!(
        stats(format!("/_wlm/stats/{id},DEFAULT_WORKLOAD_GROUP")).await,
        all
    );
    let none = stats("/_wlm/nobody/stats".to_owned()).await;
    assert_eq!(
        none["_nodes"],
        json!({"total": 0, "successful": 0, "failed": 0})
    );
    let unknown = stats("/_wlm/stats/x".to_owned()).await;
    assert_eq!(unknown["_nodes"]["failed"], 1);
    let cause = &unknown["_nodes"]["failures"][0]["caused_by"]["reason"];
    assert_eq!(cause, "WorkloadGroup with id x does not exist");
}
