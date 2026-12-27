//! Index State Management, `_plugins/_ism`, as OpenSearch 3.10.1 answers it: policies, `add`, `remove` and
//! `explain`. How a policy runs over time is in the Edgewit suite (`edgewit/ism.rs`): OpenSearch steps an index once
//! a minute at most.
//! <https://docs.opensearch.org/3.10/im-plugin/ism/api/>

use std::time::Duration;

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

pub const POLICIES: &str = "/_plugins/_ism/policies";

/// Puts `body`, a policy or a transform, at `path`. On a fresh OpenSearch the first ones race to create the plugin's
/// config index and may get "already exists" or 503 while it starts; those are tried again.
pub async fn put_config(path: &str, body: &str) -> (StatusCode, Value) {
    let mut answer = call("PUT", path, Some(body)).await;
    for _ in 0..50 {
        let error = &answer.1["error"];
        let raced = error["type"] == "resource_already_exists_exception"
            || (answer.0 == StatusCode::CONFLICT && error["type"] == "status_exception");
        let config = error["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains(".opendistro-ism-config"));
        if answer.0 != StatusCode::SERVICE_UNAVAILABLE && !(raced && config) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        answer = call("PUT", path, Some(body)).await;
    }
    answer
}

/// `value` without its `last_updated_time`s, which are the server's clock.
fn without_times(mut value: Value) -> Value {
    match &mut value {
        Value::Object(map) => {
            map.remove("last_updated_time");
            for item in map.values_mut() {
                *item = without_times(item.take());
            }
        }
        Value::Array(items) => {
            for item in items {
                *item = without_times(item.take());
            }
        }
        _ => {}
    }
    value
}

fn hot_delete_policy(description: &str, template: Option<&str>) -> Value {
    let mut policy = json!({"policy": {
        "description": description,
        "default_state": "hot",
        "states": [
            {
                "name": "hot",
                "actions": [{"rollover": {"min_doc_count": 5, "min_index_age": "1d"}}],
                "transitions": [{"state_name": "delete", "conditions": {"min_index_age": "30d"}}],
            },
            {"name": "delete", "actions": [{"delete": {}}]},
        ],
    }});
    if let Some(pattern) = template {
        policy["policy"]["ism_template"] = json!({"index_patterns": [pattern], "priority": 3});
    }
    policy
}

fn rendered_policy(id: &str, description: &str, schema_version: u64) -> Value {
    let retry = json!({"count": 3, "backoff": "exponential", "delay": "1m"});
    json!({
        "policy_id": id, "description": description, "schema_version": schema_version,
        "error_notification": null, "default_state": "hot",
        "states": [
            {
                "name": "hot",
                "actions": [{"retry": retry, "rollover": {"min_doc_count": 5, "min_index_age": "1d", "copy_alias": false}}],
                "transitions": [{"state_name": "delete", "conditions": {"min_index_age": "30d"}}],
            },
            {"name": "delete", "actions": [{"retry": retry, "delete": {}}], "transitions": []},
        ],
        "ism_template": null,
    })
}

#[tokio::test]
async fn ism_policies_are_created_read_replaced_and_deleted() {
    let id = unique_name("ism-policy");
    let path = format!("{POLICIES}/{id}");
    let body = hot_delete_policy("first", None).to_string();
    let (status, created) = put_config(&path, &body).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let seq_no = created["_seq_no"].as_u64().unwrap();
    assert_eq!(
        without_times(created),
        json!({"_id": id, "_version": 1, "_primary_term": 1, "_seq_no": seq_no,
               "policy": {"policy": rendered_policy(&id, "first", 1)}})
    );

    let got = without_times(ok("GET", &path, None).await);
    assert_eq!(
        got,
        json!({"_id": id, "_version": 1, "_seq_no": seq_no, "_primary_term": 1,
               "policy": rendered_policy(&id, "first", 31)})
    );
    let listed = without_times(ok("GET", POLICIES, None).await);
    let mine: Vec<&Value> = listed["policies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["_id"] == id.as_str())
        .collect();
    assert_eq!(
        mine,
        [
            &json!({"_id": id, "_seq_no": seq_no, "_primary_term": 1, "policy": rendered_policy(&id, "first", 31)})
        ]
    );

    let replace = hot_delete_policy("second", None).to_string();
    let (status, kind, reason) = refused("PUT", &path, Some(&replace)).await;
    assert_eq!(
        (status, kind.as_str()),
        (409, "version_conflict_engine_exception")
    );
    assert_eq!(
        reason,
        format!("[{id}]: version conflict, document already exists (current version [1])")
    );
    let stale = format!("{path}?if_seq_no={}&if_primary_term=1", seq_no + 100);
    let (status, _, reason) = refused("PUT", &stale, Some(&replace)).await;
    assert_eq!(status, 409);
    assert!(
        reason.contains(&format!("required seqNo [{}]", seq_no + 100)),
        "{reason}"
    );
    let current = format!("{path}?if_seq_no={seq_no}&if_primary_term=1");
    let replaced = ok("PUT", &current, Some(&replace)).await;
    assert_eq!(replaced["_version"], 2);
    assert_eq!(replaced["policy"]["policy"]["description"], "second");

    let deleted = ok("DELETE", &path, None).await;
    assert_eq!(deleted["result"], "deleted");
    assert_eq!(deleted["_version"], 3);
    assert_eq!(
        refused("GET", &path, None).await,
        (
            404,
            "status_exception".to_owned(),
            "Policy not found".to_owned()
        )
    );
    assert_eq!(
        refused("DELETE", &path, None).await,
        (
            404,
            "status_exception".to_owned(),
            format!("Policy {id} is not found")
        )
    );
}

#[tokio::test]
async fn ism_policies_with_errors_are_refused() {
    let state = |extra: Value| {
        let mut state = json!({"name": "hot"});
        state
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        state
    };
    let policy = |default: &str, states: Value| json!({"policy": {"description": "d", "default_state": default, "states": states}});
    let cases = [
        (
            policy("x", json!([state(json!({}))])),
            "Policy must have a valid default state",
        ),
        (
            policy("hot", json!([state(json!({})), state(json!({}))])),
            "Policy cannot have duplicate state names",
        ),
        (
            policy(
                "hot",
                json!([state(json!({"transitions": [{"state_name": "nope"}]}))]),
            ),
            "Policy contains a transition in state=hot pointing to a nonexistent state=nope",
        ),
        (
            policy("hot", json!([state(json!({"actions": [{"bogus": {}}]}))])),
            "Invalid field: [bogus] found in Actions.",
        ),
        (
            policy(
                "hot",
                json!([state(json!({"actions": [{"rollover": {"min_age": "1d"}}]}))]),
            ),
            "Invalid field: [min_age] found in RolloverAction.",
        ),
        (
            policy(
                "hot",
                json!([state(
                    json!({"actions": [{"rollover": {"min_doc_count": "x"}}]})
                )]),
            ),
            "For input string: \"x\"",
        ),
        (
            policy(
                "hot",
                json!([state(
                    json!({"transitions": [{"state_name": "hot", "conditions": {"min_index_age": "zz"}}]})
                )]),
            ),
            "failed to parse setting [min_index_age] with value [zz] as a time value: unit is missing or \
             unrecognized",
        ),
        (
            policy(
                "hot",
                json!([state(json!({"transitions": [{"state_name": "hot",
                    "conditions": {"min_doc_count": 1, "min_size": "1gb"}}]}))]),
            ),
            "Cannot provide more than one Transition condition",
        ),
        (
            policy(
                "hot",
                json!([state(
                    json!({"transitions": [{"state_name": "hot", "conditions": {"bogus": 1}}]})
                )]),
            ),
            "Invalid field: [bogus] found in Conditions.",
        ),
        (
            json!({"policy": {"description": "d", "default_state": "hot", "bogus": 1, "states": [{"name": "hot"}]}}),
            "Invalid field: [bogus] found in Policy.",
        ),
        (
            json!({"policy": {"default_state": "hot", "states": []}}),
            "description is null",
        ),
        (
            json!({"policy": {"description": "d", "states": [{"name": "hot"}]}}),
            "default_state is null",
        ),
    ];
    for (body, reason) in cases {
        let path = format!("{POLICIES}/{}", unique_name("ism-bad"));
        assert_eq!(
            refused("PUT", &path, Some(&body.to_string())).await,
            (
                400,
                "illegal_argument_exception".to_owned(),
                reason.to_owned()
            ),
            "{body}"
        );
    }
}

#[tokio::test]
async fn ism_templates_of_the_same_priority_must_not_overlap() {
    let p = unique_name("ism-tpl");
    let first = format!("{POLICIES}/{p}-a");
    let body = hot_delete_policy("d", Some(&format!("{p}-*"))).to_string();
    let (status, created) = put_config(&first, &body).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(
        without_times(created["policy"]["policy"]["ism_template"].clone()),
        json!([{"index_patterns": [format!("{p}-*")], "priority": 3}])
    );
    let second = format!("{POLICIES}/{p}-b");
    let (status, kind, reason) = refused("PUT", &second, Some(&body)).await;
    assert_eq!((status, kind.as_str()), (400, "index_management_exception"));
    assert_eq!(
        reason,
        format!(
            "New policy {p}-b has an ISM template with index pattern [{p}-*] matching existing policy templates, \
             please use a different priority than 3"
        )
    );
    ok("DELETE", &first, None).await;
}

/// Polls `explain` of `index` until it shows a policy id (OpenSearch records it in the background).
async fn explained(index: &str) -> Value {
    let mut answer = Value::Null;
    for _ in 0..100 {
        answer = ok("GET", &format!("/_plugins/_ism/explain/{index}"), None).await;
        if answer[index]["policy_id"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    answer
}

#[tokio::test]
async fn ism_add_remove_and_explain_manage_indices() {
    let p = unique_name("ism-add");
    let policy = format!("{p}-policy");
    let index = format!("{p}-000001");
    let body = hot_delete_policy("d", None).to_string();
    let (status, _) = put_config(&format!("{POLICIES}/{policy}"), &body).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(put_index(&index, None).await.status(), StatusCode::OK);
    let uuid =
        ok("GET", &format!("/{index}"), None).await[&index]["settings"]["index"]["uuid"].clone();

    let unmanaged = ok("GET", &format!("/_plugins/_ism/explain/{index}"), None).await;
    assert_eq!(
        unmanaged,
        json!({index.clone(): {"index.plugins.index_state_management.policy_id": null,
            "index.opendistro.index_state_management.policy_id": null, "enabled": null},
            "total_managed_indices": 0})
    );
    let add = format!("/_plugins/_ism/add/{index}");
    let with_policy = json!({"policy_id": policy}).to_string();
    assert_eq!(
        ok("POST", &add, Some(&with_policy)).await,
        json!({"updated_indices": 1, "failures": false, "failed_indices": []})
    );
    assert_eq!(
        ok("POST", &add, Some(&with_policy)).await,
        json!({"updated_indices": 0, "failures": true, "failed_indices": [{"index_name": index, "index_uuid": uuid,
            "reason": "This index already has a policy, use the update policy API to update index policies"}]})
    );
    let missing = format!("/_plugins/_ism/add/{p}-missing");
    assert_eq!(
        ok("POST", &missing, Some(&with_policy)).await,
        json!({"updated_indices": 0, "failures": false, "failed_indices": []})
    );
    assert_eq!(
        refused("POST", &add, Some(r#"{"policy_id":"no-such-policy"}"#)).await,
        (
            404,
            "status_exception".to_owned(),
            "Could not find policy=no-such-policy".to_owned()
        )
    );
    assert_eq!(
        refused("POST", &add, Some("{}")).await,
        (
            400,
            "illegal_argument_exception".to_owned(),
            "Missing policy_id".to_owned()
        )
    );

    let explained = explained(&index).await;
    let entry = &explained[&index];
    assert_eq!(entry["policy_id"], policy.as_str(), "{explained}");
    assert_eq!(
        entry["index.plugins.index_state_management.policy_id"],
        policy.as_str()
    );
    assert_eq!(entry["index"], index.as_str());
    assert_eq!(entry["index_uuid"], uuid);
    assert_eq!(entry["enabled"], true);
    assert_eq!(explained["total_managed_indices"], 1);

    let remove = format!("/_plugins/_ism/remove/{index}");
    assert_eq!(
        ok("POST", &remove, None).await,
        json!({"updated_indices": 1, "failures": false, "failed_indices": []})
    );
    assert_eq!(
        ok("POST", &remove, None).await,
        json!({"updated_indices": 0, "failures": true, "failed_indices": [{"index_name": index, "index_uuid": uuid,
            "reason": "This index does not have a policy to remove"}]})
    );
    let (status, kind, _) =
        refused("POST", &format!("/_plugins/_ism/remove/{p}-missing"), None).await;
    assert_eq!((status, kind.as_str()), (404, "index_not_found_exception"));
    assert_eq!(
        refused("GET", &format!("/_plugins/_ism/explain/{p}-missing"), None).await,
        (
            400,
            "action_request_validation_exception".to_owned(),
            "Validation Failed: 1: no documents to get;".to_owned()
        )
    );
    delete_index_quietly(&index).await;
    ok("DELETE", &format!("{POLICIES}/{policy}"), None).await;
}

#[tokio::test]
async fn ism_template_puts_new_matching_indices_under_its_policy() {
    let p = unique_name("ism-auto");
    let policy = format!("{p}-policy");
    let body = hot_delete_policy("d", Some(&format!("{p}-*"))).to_string();
    let (status, _) = put_config(&format!("{POLICIES}/{policy}"), &body).await;
    assert_eq!(status, StatusCode::CREATED);
    let index = format!("{p}-000001");
    let other = unique_name("ism-other");
    assert_eq!(put_index(&index, None).await.status(), StatusCode::OK);
    assert_eq!(put_index(&other, None).await.status(), StatusCode::OK);

    let explained = explained(&index).await;
    assert_eq!(
        explained[&index]["policy_id"],
        policy.as_str(),
        "{explained}"
    );
    let unmanaged = ok("GET", &format!("/_plugins/_ism/explain/{other}"), None).await;
    assert_eq!(unmanaged[&other]["enabled"], Value::Null);
    delete_index_quietly(&index).await;
    delete_index_quietly(&other).await;
    ok("DELETE", &format!("{POLICIES}/{policy}"), None).await;
}
