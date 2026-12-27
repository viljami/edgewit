//! Rules that put searches in workload groups (ADR 0411). The answers are those of OpenSearch 3.10.1 with its workload
//! management plugin, which its default distribution does not have.

mod common;

use axum::http::{Method, StatusCode};
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

const RULES: &str = "/_rules/workload_group";

async fn set(server: &AppServer, name: &str, value: Value) {
    let body = json!({"persistent": {name: value}});
    let set = server.put("/_cluster/settings").json(&body).await;
    set.assert_status_ok();
}

/// A node with the groups `a` and `b`: their ids.
async fn grouped() -> (AppServer, [String; 2]) {
    let server = server();
    set(&server, "wlm.workload_group.mode", json!("enabled")).await;
    let mut ids = [String::new(), String::new()];
    for (id, name) in ids.iter_mut().zip(["a", "b"]) {
        let body =
            json!({"name": name, "resiliency_mode": "monitor", "resource_limits": {"cpu": 0.1}});
        let made = server.put("/_wlm/workload_group").json(&body).await;
        made.assert_status_ok();
        *id = made.json::<Value>()["_id"].as_str().expect("an id").into();
    }
    (server, ids)
}

/// Makes a rule of `indices` for `group`: the answer.
async fn rule(server: &AppServer, indices: &[&str], group: &str) -> Value {
    let body = json!({"description": "d", "index_pattern": indices, "workload_group": group});
    let made = server.put(RULES).json(&body).await;
    made.assert_status_ok();
    made.json()
}

fn error(answer: &Value) -> (&str, &str) {
    let text = |name: &str| answer["error"][name].as_str().unwrap_or_default();
    (text("type"), text("reason"))
}

#[tokio::test]
async fn a_rule_is_made_changed_shown_and_removed() {
    let (server, [a, b]) = grouped().await;
    let none = server.get(RULES).await.json::<Value>();
    assert_eq!(none, json!({"rules": []}));
    let mut made = rule(&server, &["logs*"], &a).await;
    let at = made["updated_at"].as_str().expect("a time").to_owned();
    assert_eq!((at.len(), at.chars().last()), (24, Some('Z')), "{at}");
    let path = format!("{RULES}/{}", made["id"].as_str().expect("an id"));

    let changed = server.put(&path).json(&json!({"workload_group": b})).await;
    let changed = changed.json::<Value>();
    made["workload_group"] = json!(b);
    made["updated_at"] = changed["updated_at"].clone();
    assert_eq!(changed, made);
    let id = made["id"].as_str().unwrap_or_default();
    let by_id = format!("{RULES}?id={id}");
    let by_index = format!("{RULES}?index_pattern=logs*,x&pretty=false");
    for path in [RULES, &path, &by_id, &by_index] {
        let shown = server.get(path).await.json::<Value>();
        assert_eq!(shown, json!({"rules": [made]}), "{path}");
    }
    for nothing in ["index_pattern=x", "principal.role=x", "search_after=zz"] {
        let shown = server.get(&format!("{RULES}?{nothing}")).await;
        assert_eq!(shown.json::<Value>(), none, "{nothing}");
    }

    let used = server.delete("/_wlm/workload_group/b").await;
    used.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    let reason = format!(
        "b workload group has rules with ids: [{id}] .Please delete them first otherwise system will be an \
         inconsistent state."
    );
    let expected = ("illegal_state_exception", reason.as_str());
    assert_eq!(error(&used.json()), expected);
    for was_there in [true, false] {
        let deleted = server.delete(&path).await;
        deleted.assert_status_ok();
        assert_eq!(deleted.json::<Value>(), json!({"acknowledged": was_there}));
    }
    let deleted = server.delete("/_wlm/workload_group/b").await;
    deleted.assert_status_ok();
}

const NO_FEATURE: &str =
    "Couldn't find a feature type with name: nope. Make sure you have registered it.";

#[rstest]
#[case::list(
    Method::GET,
    "/_rules/nope",
    "",
    404,
    "resource_not_found_exception",
    NO_FEATURE
)]
#[case::one(
    Method::GET,
    "/_rules/nope/x",
    "",
    404,
    "resource_not_found_exception",
    NO_FEATURE
)]
#[case::create(
    Method::PUT,
    "/_rules/nope",
    "{}",
    404,
    "resource_not_found_exception",
    NO_FEATURE
)]
#[case::update(
    Method::PUT,
    "/_rules/nope/x",
    "{}",
    404,
    "resource_not_found_exception",
    NO_FEATURE
)]
#[case::delete(
    Method::DELETE,
    "/_rules/nope/x",
    "",
    404,
    "resource_not_found_exception",
    NO_FEATURE
)]
#[case::no_rule(
    Method::GET,
    "/_rules/workload_group/x",
    "",
    404,
    "resource_not_found_exception",
    "Rule with ID x not found."
)]
#[case::no_rule_to_change(
    Method::PUT,
    "/_rules/workload_group/x",
    "{}",
    404,
    "resource_not_found_exception",
    "Rule with ID x not found."
)]
#[case::no_body(
    Method::PUT,
    RULES,
    "",
    400,
    "parse_exception",
    "request body is required"
)]
#[case::no_change(
    Method::PUT,
    "/_rules/workload_group/x",
    "",
    400,
    "parse_exception",
    "request body is required"
)]
#[case::no_object(
    Method::PUT,
    RULES,
    "[]",
    400,
    "x_content_parse_exception",
    "Expected START_OBJECT token but found [null]"
)]
#[case::nothing(
    Method::PUT,
    RULES,
    "{}",
    500,
    "illegal_state_exception",
    "Cannot compute ID: required fields are missing."
)]
#[case::unknown_group(
    Method::PUT,
    RULES,
    r#"{"description":"d","index_pattern":["a"],"workload_group":"x"}"#,
    400,
    "illegal_argument_exception",
    "org.opensearch.common.ValidationException: Validation Failed: 1: x is not a valid workload group id.;"
)]
#[case::empty_index(
    Method::GET,
    "/_rules/workload_group?index_pattern=",
    "",
    400,
    "illegal_argument_exception",
    "Invalid attribute value for: index_pattern : String cannot be empty or over 100 characters."
)]
#[case::empty_id(
    Method::GET,
    "/_rules/workload_group?id=",
    "",
    400,
    "illegal_argument_exception",
    "id cannot be empty."
)]
#[case::empty_page(
    Method::GET,
    "/_rules/workload_group?search_after=",
    "",
    400,
    "illegal_argument_exception",
    "search_after cannot be empty."
)]
#[case::unknown_parameter(
    Method::GET,
    "/_rules/workload_group?x=1",
    "",
    400,
    "illegal_argument_exception",
    "request [/_rules/workload_group] contains unrecognized parameter: [x]"
)]
#[case::unknown_parameter_to_delete(
    Method::DELETE,
    "/_rules/workload_group/x?x=1",
    "",
    400,
    "illegal_argument_exception",
    "request [/_rules/workload_group/x] contains unrecognized parameter: [x]"
)]
#[tokio::test]
async fn a_request_that_cannot_be_is_refused(
    server: AppServer,
    #[case] method: Method,
    #[case] path: &str,
    #[case] body: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let request = server
        .method(method, path)
        .content_type("application/json")
        .bytes(body.to_owned().into());
    let refused = request.await;
    assert_eq!(refused.status_code().as_u16(), status);
    assert_eq!(error(&refused.json()), (kind, reason));
}

#[tokio::test]
async fn there_are_as_many_rules_as_the_setting_says() {
    let (server, [a, _]) = grouped().await;
    set(&server, "wlm.autotagging.max_rules", json!(10)).await;
    for index in 0..10 {
        rule(&server, &[&index.to_string()], &a).await;
    }
    let body = json!({"description": "d", "index_pattern": ["x"], "workload_group": a});
    let refused = server.put(RULES).json(&body).await;
    refused.assert_status(StatusCode::TOO_MANY_REQUESTS);
    let reason = "This create operation will violate the cardinality limit of 10. Please delete some stale or \
                  redundant rules first";
    let expected = ("rejected_execution_exception", reason);
    assert_eq!(error(&refused.json()), expected);
}

#[rstest]
#[case::few(9, ">= 10")]
#[case::many(501, "<= 500")]
#[tokio::test]
async fn the_most_rules_have_bounds(server: AppServer, #[case] most: u64, #[case] bound: &str) {
    let body = json!({"persistent": {"wlm.autotagging.max_rules": most}});
    let refused = server.put("/_cluster/settings").json(&body).await;
    refused.assert_status_bad_request();
    let reason = format!(
        "Failed to parse value [{most}] for setting [wlm.autotagging.max_rules] must be {bound}"
    );
    assert_eq!(error(&refused.json()).1, reason);
}

/// The completed searches of the groups with `ids`, and of all others.
async fn counts(server: &AppServer, [a, b]: &[String; 2]) -> [u64; 3] {
    let stats = server.get("/_wlm/_local/stats").await.json::<Value>();
    let mut nodes = stats.as_object().expect("an object").values();
    let groups = nodes.find_map(|node| node.get("workload_groups"));
    let groups = groups.expect("the groups");
    [a, b, "DEFAULT_WORKLOAD_GROUP"].map(|id| {
        let count = groups[id]["total_completions"].as_u64();
        count.expect("a count")
    })
}

/// A search counts twice: as a whole, and for the part of the node.
#[rstest]
#[case::search("/logs/_search", "{}", [2, 0, 0])]
#[case::pattern("/log*/_search", "{}", [2, 0, 0])]
#[case::no_index("/_search", "{}", [0, 0, 2])]
#[case::no_rule("/x/_search", "{}", [0, 0, 2])]
#[case::count("/web/_count", "{}", [0, 2, 0])]
#[case::count_of_all("/_count", "{}", [0, 0, 2])]
#[case::sql("/_plugins/_sql", r#"{"query":"SELECT * FROM web"}"#, [0, 2, 0])]
#[case::several(
    "/_msearch",
    "{\"index\":\"web\"}\n{}\n{\"index\":\"logs\"}\n{}\n{}\n{}\n{\"index\":\"web\"}\n{}\n",
    [2, 2, 2]
)]
#[case::several_of_one("/logs/_msearch", "{}\n{}\n", [2, 0, 0])]
#[tokio::test]
async fn a_search_goes_to_the_group_of_its_indices(
    #[case] path: &str,
    #[case] body: &str,
    #[case] expected: [u64; 3],
) {
    let (server, ids) = grouped().await;
    for index in ["logs", "web"] {
        let settings = json!({"settings": {"number_of_shards": 1}});
        let made = server.put(&format!("/{index}")).json(&settings).await;
        made.assert_status_ok();
    }
    rule(&server, &["log*"], &ids[0]).await;
    rule(&server, &["web"], &ids[1]).await;
    let request = server.post(path).content_type("application/json");
    request.bytes(body.to_owned().into()).await;
    assert_eq!(counts(&server, &ids).await, expected);
}

/// The searches of several groups run in batches, and their answers are in the order of the request.
#[tokio::test]
async fn several_searches_are_answered_in_their_order() {
    let (server, ids) = grouped().await;
    for (index, count) in [("logs", 1), ("web", 2)] {
        for id in 0..count {
            let path = format!("/{index}/_doc/{id}?refresh=true");
            let written = server.put(&path).json(&json!({})).await;
            written.assert_status(StatusCode::CREATED);
        }
        let group = &ids[count - 1];
        rule(&server, &[index], group).await;
    }
    let names = ["web", "logs", "none", "web", "logs"];
    let body: Vec<String> = names
        .iter()
        .map(|name| format!("{{\"index\":\"{name}\"}}\n{{}}\n"))
        .collect();
    let request = server.post("/_msearch").content_type("application/json");
    let answer = request.bytes(body.concat().into()).await.json::<Value>();
    let answers = answer["responses"].as_array().expect("answers").iter();
    let totals: Vec<&Value> = answers
        .map(|answer| &answer["hits"]["total"]["value"])
        .collect();
    let expected = [json!(2), json!(1), Value::Null, json!(2), json!(1)];
    assert_eq!(totals, expected.iter().collect::<Vec<_>>());
}

/// The pages of a scroll are in the group of the indices that the first request named.
#[tokio::test]
async fn the_pages_of_a_scroll_stay_in_the_group() {
    let (server, ids) = grouped().await;
    for id in 0..2 {
        let path = format!("/logs/_doc/{id}?refresh=true");
        let written = server.put(&path).json(&json!({})).await;
        written.assert_status(StatusCode::CREATED);
    }
    rule(&server, &["lo*"], &ids[1]).await;
    let first = server.post("/logs/_search?scroll=1m&size=1").await;
    let scroll = first.json::<Value>()["_scroll_id"].take();
    let next = server.post("/_search/scroll");
    let next = next.json(&json!({"scroll_id": scroll})).await;
    next.assert_status_ok();
    assert_eq!(counts(&server, &ids).await, [0, 4, 0]);
}
