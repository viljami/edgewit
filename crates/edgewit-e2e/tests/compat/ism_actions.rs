//! The actions an ISM policy may name, as OpenSearch 3.10.1 reads, shows and refuses them. What they do to an index is
//! in Edgewit's own suite (`snapshot_jobs/actions.rs`): OpenSearch takes a minute for each step.
//! <https://docs.opensearch.org/3.10/im-plugin/ism/policies/#actions>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, unique_name},
    ism::{POLICIES, put_config},
    mapped_source::answers,
};

fn policy(action: &Value) -> String {
    json!({"policy": {
        "description": "one action",
        "default_state": "only",
        "states": [{"name": "only", "actions": [action]}],
    }})
    .to_string()
}

/// OpenSearch shows the retry it takes when a policy gives none.
#[rstest]
#[case::close(json!({"close": {}}), json!({"close": {}}))]
#[case::open(json!({"open": {}}), json!({"open": {}}))]
#[case::read_only(json!({"read_only": {}}), json!({"read_only": {}}))]
#[case::read_write(json!({"read_write": {}}), json!({"read_write": {}}))]
#[case::delete(json!({"delete": {}}), json!({"delete": {}}))]
#[case::replica_count(
    json!({"replica_count": {"number_of_replicas": 0}}),
    json!({"replica_count": {"number_of_replicas": 0}})
)]
#[case::a_number_in_a_string(
    json!({"replica_count": {"number_of_replicas": "1"}}),
    json!({"replica_count": {"number_of_replicas": 1}})
)]
#[case::a_fraction(
    json!({"replica_count": {"number_of_replicas": 1.5}}),
    json!({"replica_count": {"number_of_replicas": 1}})
)]
#[case::index_priority(
    json!({"index_priority": {"priority": 0}}),
    json!({"index_priority": {"priority": 0}})
)]
#[case::force_merge(
    json!({"force_merge": {"max_num_segments": 1}}),
    json!({"force_merge": {"max_num_segments": 1}})
)]
#[case::timeout(json!({"timeout": "1h", "close": {}}), json!({"timeout": "1h", "close": {}}))]
#[tokio::test]
async fn an_action_is_stored_and_shown(#[case] given: Value, #[case] mut shown: Value) {
    let path = format!("{POLICIES}/{}", unique_name("ism-action"));
    let (status, created) = put_config(&path, &policy(&given)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");

    let stored = ok("GET", &path, None).await;

    shown["retry"] = json!({"count": 3, "backoff": "exponential", "delay": "1m"});
    assert_eq!(
        stored["policy"]["states"][0]["actions"],
        json!([shown]),
        "{stored}"
    );
    call("DELETE", &path, None).await;
}

const FIELD: &str = "illegal_argument_exception";
const PARSING: &str = "parsing_exception";

#[rstest]
#[case::a_field_in_close(json!({"close": {"x": 1}}), PARSING, END)]
#[case::a_field_in_open(json!({"open": {"x": 1}}), PARSING, END)]
#[case::a_field_in_read_only(json!({"read_only": {"x": 1}}), PARSING, END)]
#[case::a_field_in_read_write(json!({"read_write": {"x": {"y": 2}}}), PARSING, END)]
#[case::a_field_in_delete(json!({"delete": {"x": 1}}), PARSING, END)]
#[case::null(
    json!({"read_only": null}), PARSING,
    "Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_NULL]"
)]
#[case::a_number(
    json!({"replica_count": 5}), PARSING,
    "Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_NUMBER]"
)]
#[case::a_string(
    json!({"index_priority": "5"}), PARSING,
    "Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_STRING]"
)]
#[case::a_boolean(
    json!({"close": true}), PARSING,
    "Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_BOOLEAN]"
)]
#[case::an_array(
    json!({"force_merge": []}), PARSING,
    "Failed to parse object: expecting token of type [START_OBJECT] but found [START_ARRAY]"
)]
#[case::negative_replicas(
    json!({"replica_count": {"number_of_replicas": -1}}), FIELD,
    "ReplicaCountAction number_of_replicas value must be a non-negative number"
)]
#[case::replicas_that_are_no_number(
    json!({"replica_count": {"number_of_replicas": "x"}}), "number_format_exception",
    "For input string: \"x\""
)]
#[case::unknown_field_of_replica_count(
    json!({"replica_count": {"x": 1}}), FIELD,
    "Invalid field: [x] found in ReplicaCountActionConfig."
)]
#[case::no_priority(json!({"index_priority": {}}), FIELD, "priority is null")]
#[case::negative_priority(
    json!({"index_priority": {"priority": -1}}), FIELD,
    "IndexPriorityAction index_priority value must be a non-negative number"
)]
#[case::unknown_field_of_index_priority(
    json!({"index_priority": {"x": 1}}), FIELD,
    "Invalid field: [x] found in IndexPriorityActionConfig."
)]
#[case::no_segments(
    json!({"force_merge": {}}), FIELD, "ForceMergeActionConfig maxNumSegments is null"
)]
#[case::zero_segments(
    json!({"force_merge": {"max_num_segments": 0}}), FIELD,
    "Force merge {max_num_segments} must be greater than 0"
)]
#[case::unknown_field_of_force_merge(
    json!({"force_merge": {"max_num_segments": 1, "wait_for_completion": false}}), FIELD,
    "Invalid field: [wait_for_completion] found in ForceMergeActionConfig."
)]
#[tokio::test]
async fn an_action_with_an_error_is_refused(
    #[case] action: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let path = format!("{POLICIES}/{}", unique_name("ism-action"));

    assert_eq!(
        refused("PUT", &path, Some(&policy(&action))).await,
        (400, kind.to_owned(), reason.to_owned())
    );
}

const END: &str =
    "Failed to parse object: expecting token of type [END_OBJECT] but found [FIELD_NAME]";

/// `number_of_replicas` is required; OpenSearch names it with a Java object of its own, so only the kind is compared.
#[tokio::test]
async fn replica_count_needs_its_number() {
    let path = format!("{POLICIES}/{}", unique_name("ism-action"));

    let (status, kind, reason) =
        refused("PUT", &path, Some(&policy(&json!({"replica_count": {}})))).await;

    assert_eq!((status, kind.as_str()), (400, FIELD));
    assert!(reason.ends_with(" is null"), "{reason}");
}

/// A closed index cannot be put under a policy.
#[tokio::test]
async fn a_closed_index_is_not_managed() {
    let index = unique_name("ism-closed");
    let path = format!("{POLICIES}/{index}");
    let (status, created) = put_config(&path, &policy(&json!({"open": {}}))).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    ok("PUT", &format!("/{index}"), None).await;
    ok("POST", &format!("/{index}/_close"), None).await;

    let added = ok(
        "POST",
        &format!("/_plugins/_ism/add/{index}"),
        Some(&json!({"policy_id": index}).to_string()),
    )
    .await;

    assert_eq!(added["updated_indices"], 0, "{added}");
    assert_eq!(added["failures"], true, "{added}");
    assert_eq!(
        added["failed_indices"][0]["reason"], "This index is closed",
        "{added}"
    );
    call("DELETE", &format!("/{index}"), None).await;
    call("DELETE", &path, None).await;
}

/// The index settings that the action `rollover` reads.
#[tokio::test]
async fn an_index_says_how_it_rolls_over() {
    let id = unique_name("rolls");
    let plugin = "plugins.index_state_management";
    let alias = format!("{plugin}.rollover_alias");
    let skip = format!("{plugin}.rollover_skip");
    let shown = "/ID/_settings?filter_path=*.settings.index.plugins";
    let requests = [
        (
            "PUT",
            "/ID",
            json!({"settings": {&alias: "a", &skip: true}}),
        ),
        ("GET", shown, Value::Null),
        ("PUT", "/ID/_settings", json!({&skip: "x"})),
        (
            "PUT",
            "/ID/_settings",
            json!({&alias: null, &skip: "false"}),
        ),
        ("GET", shown, Value::Null),
        ("PUT", "/ID/_settings", json!({&skip: null})),
        ("GET", shown, Value::Null),
    ];
    let found = answers(&id, &requests).await;
    delete_index_quietly(&id).await;
    insta::assert_json_snapshot!(found);
}
