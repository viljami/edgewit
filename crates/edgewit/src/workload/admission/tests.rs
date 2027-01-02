use std::{collections::BTreeSet, time::Duration};

use axum::http::StatusCode;
use edgewit_core::search::request;
use edgewit_security::{
    SecurityConfig,
    privileges::{Privileges, Rules},
    user::User,
};
use rstest::rstest;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::*;
use crate::workload::tests::{keep as keep_group, keep_rule};

/// A node with the group `g`, which has `fields`, in the mode `mode`.
fn node(mode: &str, fields: &Value) -> Arc<Node> {
    let node = Arc::new(Node::default());
    let set = json!({settings::MODE: mode});
    node.settings
        .set_transient(set.as_object().expect("an object"));
    keep_group(&node.workload, "g", fields);
    node
}

/// A search on `node` with the header `id`, of `user`, whose role has the first letter of the name.
fn search(node: &Arc<Node>, id: &str, user: Option<&str>) -> Joined {
    let user = user.map(|name| {
        let mut user = User::anonymous();
        name.clone_into(&mut user.name);
        // Those who start with the same letter have the same role.
        let roles = BTreeSet::from([format!("role-{}", &name[..1])]);
        let config = SecurityConfig::default();
        let privileges = Privileges::compile(&config, roles, &user, &Rules::default());
        Arc::new(Subject { user, privileges })
    });
    Joined::at(Place {
        node: Arc::clone(node),
        id: HeaderValue::from_str(id).ok(),
        user,
        is_admitted: false,
        costs: Costs::default(),
        task: None,
    })
}

/// The group of a search of `logs`, which rules put in `al` for the user `al` and in `logs` for all others.
#[rstest]
#[case::by_index("enabled", "logs", None, None, "logs")]
#[case::another_index("enabled", "web", None, None, "DEFAULT_WORKLOAD_GROUP")]
#[case::no_index("enabled", "", None, None, "DEFAULT_WORKLOAD_GROUP")]
#[case::by_name("enabled", "logs", None, Some("al"), "al")]
#[case::by_role("enabled", "logs", None, Some("bob"), "bobs")]
#[case::another_user("enabled", "logs", None, Some("cy"), "logs")]
#[case::only_counted("monitor_only", "logs", None, None, "logs")]
#[case::turned_off("disabled", "logs", None, None, "DEFAULT_WORKLOAD_GROUP")]
#[case::own_header("enabled", "logs", Some("al"), None, "al")]
#[case::unknown_header("enabled", "logs", Some("x"), None, "DEFAULT_WORKLOAD_GROUP")]
#[tokio::test]
async fn a_rule_puts_a_search_in_a_group(
    #[case] mode: &str,
    #[case] indices: &str,
    #[case] header: Option<&str>,
    #[case] user: Option<&str>,
    #[case] group: &str,
) {
    let node = node(mode, &json!({}));
    for (group, attributes) in [
        ("logs", json!({"index_pattern": ["logs"]})),
        ("al", json!({"principal": {"username": ["al"]}})),
        ("bobs", json!({"principal": {"role": ["role-b"]}})),
    ] {
        let small = json!({"resource_limits": {"cpu": 0.1}});
        keep_group(&node.workload, group, &small);
        keep_rule(&node.workload, group, &attributes);
    }
    let mut place = search(&node, "", user).place;
    place.id = header.and_then(|id| HeaderValue::from_str(id).ok());
    let found = CURRENT.scope(place, async { joined(&node, indices) });
    assert_eq!(found.await.id(), group);
}

/// A part of a search stays in the group that the search is in.
#[tokio::test]
async fn a_rule_leaves_a_search_that_was_let_in_where_it_is() {
    let node = node("enabled", &json!({}));
    keep_rule(&node.workload, "g", &json!({"index_pattern": ["logs"]}));
    let mut place = search(&node, "", None).place;
    place.id = None;
    place.is_admitted = true;
    let found = CURRENT.scope(place, async { joined(&node, "logs") });
    assert_eq!(found.await.id(), edgewit_workload::DEFAULT_GROUP);
}

/// What `search` answers.
async fn answer(search: Joined) -> Result<(), String> {
    let answered = search.run(async { Ok::<_, OpenSearchError>(()) }).await;
    answered.map_err(|refused| {
        assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
        refused.reason().to_owned()
    })
}

/// What a second search with the header `id` answers while `first` runs.
async fn beside(first: Joined, second: Joined) -> Result<(), String> {
    let (done, waits) = oneshot::channel::<()>();
    let (runs, started) = oneshot::channel();
    let first = tokio::spawn(first.run(async move {
        let _ = runs.send(());
        let _ = waits.await;
        Ok::<_, OpenSearchError>(())
    }));
    started.await.expect("it runs");
    let answered = answer(second).await;
    let _ = done.send(());
    first.await.expect("no panic").expect("an answer");
    answered
}

const FULL: &str =
    "Request throttled: workload group [g] reached its per-node limit of 1 concurrent requests.";

#[rstest]
#[case::enforced("enabled", json!({}), "g", Err(FULL))]
#[case::soft("enabled", json!({"resiliency_mode": "soft"}), "g", Err(FULL))]
#[case::monitored("enabled", json!({"resiliency_mode": "monitor"}), "g", Ok(()))]
#[case::only_counted("monitor_only", json!({}), "g", Ok(()))]
#[case::another_group("enabled", json!({}), "h", Ok(()))]
#[case::two_at_once("enabled", json!({"throttling": {"node_limit": 2}}), "g", Ok(()))]
#[case::shared(
    "enabled",
    json!({"throttling": {"shared_limit": 1}}),
    "g",
    Err("Request throttled: workload group [g] reached its shared limit of 1 concurrent requests.")
)]
#[case::one_more_shared("enabled", json!({"throttling": {"node_limit": 1, "shared_limit": 1}}), "g", Ok(()))]
#[tokio::test]
async fn a_group_runs_as_many_searches_as_it_may(
    #[case] mode: &str,
    #[case] fields: Value,
    #[case] second: &str,
    #[case] expected: Result<(), &str>,
) {
    let mut all = json!({"throttling": {"node_limit": 1}});
    for (key, value) in fields.as_object().expect("an object") {
        all[key] = value.clone();
    }
    let node = node(mode, &all);
    let of = |id| search(&node, id, None);
    assert_eq!(
        beside(of("g"), of(second)).await,
        expected.map_err(str::to_owned)
    );
    assert_eq!(answer(of("g")).await, Ok(()), "the first one is done");
    let counts = node.workload.counts()["g"];
    let is_monitored = fields["resiliency_mode"] == "monitor";
    assert_eq!(counts.total_throttled, u64::from(expected.is_err()));
    assert_eq!(counts.total_would_throttle, u64::from(is_monitored));
    let searches = 3 - u64::from(expected.is_err()) - u64::from(second != "g");
    assert_eq!(counts.total_completions, searches);
}

#[rstest]
#[case::same("username", Some("ann"), Some("username [ann]"))]
#[case::another("username", Some("amy"), None)]
#[case::nobody("username", None, None)]
#[case::same_role("role", Some("amy"), Some("role [role-a]"))]
#[case::another_role("role", Some("bob"), None)]
#[tokio::test]
async fn users_may_have_a_limit_each(
    #[case] by: &str,
    #[case] second: Option<&str>,
    #[case] refused: Option<&str>,
) {
    let node = node(
        "enabled",
        &json!({"throttling": {"by": by, "node_limit": 1}}),
    );
    let of = |user| search(&node, "g", user);
    let expected = refused.map_or(Ok(()), |who| {
        Err(format!(
            "Request throttled: workload group [g] for {who} reached its per-node limit of 1 concurrent requests."
        ))
    });
    assert_eq!(beside(of(Some("ann")), of(second)).await, expected);
}

#[tokio::test]
async fn a_search_within_another_is_let_in_with_it() {
    let node = node("enabled", &json!({"throttling": {"node_limit": 1}}));
    let outer = search(&node, "g", None);
    let inner = async { answer(joined(&Arc::default(), "")).await.map_err(refused) };
    assert!(outer.run(inner).await.is_ok());
    assert_eq!(node.workload.counts()["g"].total_completions, 1);
}

#[rstest]
#[case::enforced("enabled", "enforced", 0.41, true)]
#[case::at_the_limit("enabled", "enforced", 0.4, false)]
#[case::monitored("enabled", "monitor", 0.41, false)]
#[case::soft("enabled", "soft", 0.41, false)]
#[case::only_counted("monitor_only", "enforced", 0.41, false)]
#[tokio::test]
async fn a_group_past_its_limit_gets_no_new_search(
    #[case] mode: &str,
    #[case] of_group: &str,
    #[case] usage: f64,
    #[case] is_refused: bool,
) {
    let node = node(mode, &json!({"resiliency_mode": of_group}));
    node.workload.tally("g").counts().cpu.current_usage = usage;
    let reason = "WorkloadGroup g is already contended. CPU limit is breaching for workload group g, 0.4 < 0.41, wlm \
                  mode is ENFORCED. ";
    let expected = if is_refused {
        Err(reason.to_owned())
    } else {
        Ok(())
    };
    assert_eq!(answer(search(&node, "g", None)).await, expected);
    let counts = node.workload.counts()["g"];
    let refused = u64::from(is_refused);
    assert_eq!(
        (counts.total_rejections, counts.cpu.rejections),
        (refused, refused)
    );
    assert_eq!(counts.memory.rejections, 0);
    assert_eq!(counts.total_completions, 1 - refused);
}

#[rstest]
#[case::nothing(json!({}), "{}", "{}")]
#[case::of_the_group(
    json!({"search.default_search_timeout": "2s"}),
    r#"{"size":1}"#,
    r#"{"size":1,"timeout":"2s"}"#
)]
#[case::its_own(
    json!({"search.default_search_timeout": "2s"}),
    r#"{"timeout":"9s"}"#,
    r#"{"timeout":"9s"}"#
)]
#[case::overridden(
    json!({"search.default_search_timeout": "2s", "override_request_values": true}),
    r#"{"size":1,"timeout":"9s"}"#,
    r#"{"size":1               ,"timeout":"2s"}"#
)]
fn a_group_has_a_timeout(#[case] settings: Value, #[case] body: &str, #[case] expected: &str) {
    let node = node("enabled", &json!({"settings": settings}));
    let parse = |body: &str| {
        let body = request::body(body.as_bytes()).expect("a body");
        request::search(body.as_ref(), None, None).expect("a search")
    };
    let mut parsed = parse(body);
    let sent = search(&node, "g", None).time_out(&mut parsed, body.to_owned().into());
    let sent = std::str::from_utf8(&sent).expect("text");
    assert_eq!(
        sent.split_whitespace().collect::<String>(),
        expected.split_whitespace().collect::<String>()
    );
    assert_eq!(parsed.timeout, parse(expected).timeout);
}

const SECOND: Option<Duration> = Some(Duration::from_secs(1));
const MINUTE: Option<Duration> = Some(Duration::from_secs(60));

#[rstest]
#[case::nothing(json!({}), None, None)]
#[case::its_own(json!({}), Some(cancel::Limit(MINUTE)), MINUTE)]
#[case::of_the_group(json!({"search.cancel_after_time_interval": "1s"}), None, SECOND)]
#[case::its_own_first(json!({"search.cancel_after_time_interval": "1s"}), Some(cancel::Limit(MINUTE)), MINUTE)]
#[case::none_of_its_own(json!({"search.cancel_after_time_interval": "1s"}), Some(cancel::Limit(None)), None)]
#[case::overridden(
    json!({"search.cancel_after_time_interval": "1s", "override_request_values": true}),
    Some(cancel::Limit(MINUTE)),
    SECOND
)]
fn a_group_limits_how_long_a_search_takes(
    #[case] settings: Value,
    #[case] asked: Option<cancel::Limit>,
    #[case] expected: Option<Duration>,
) {
    let node = node("enabled", &json!({"settings": settings}));
    assert_eq!(search(&node, "g", None).limit(asked), expected);
}

#[tokio::test]
async fn the_group_goes_to_the_other_nodes() {
    assert_eq!(headers().get(HEADER), None);
    let place = search(&node("enabled", &json!({})), "g", None).place;
    let sent = CURRENT.scope(place, async { headers() }).await;
    assert_eq!(
        sent.get("workloadGroupId"),
        Some(&HeaderValue::from_static("g"))
    );
}
