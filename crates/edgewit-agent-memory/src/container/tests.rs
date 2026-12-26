use rstest::rstest;
use serde_json::{Value, json};

use super::{New, change, config, show};
use crate::access::User;

fn random() -> String {
    "0a1b2c3d".to_owned()
}

fn read(body: &Value) -> Result<New, (u16, &'static str, String)> {
    New::read(body, &random).map_err(|refusal| (refusal.status, refusal.kind, refusal.reason))
}

fn document(body: &Value) -> Value {
    read(body).expect("a container").document(None, 5)
}

#[test]
fn a_container_is_kept_with_who_made_it() {
    let body = json!({
        "name": "a", "description": "d", "memory_container_id": "my-box", "backend_roles": ["sales"],
        "configuration": {
            "llm_id": "l", "embedding_model_type": "SPARSE_ENCODING", "embedding_model_id": "s",
            "strategies": [{"type": "SUMMARY", "namespace": ["session_id"]}],
        },
    });
    let new = read(&body).expect("a container");
    assert_eq!(new.id.as_deref(), Some("my-box"));
    let owner = User {
        name: "bob".to_owned(),
        backend_roles: vec!["hr".to_owned()],
        roles: vec!["writer".to_owned()],
    };
    let expected = json!({
        "name": "a", "description": "d", "backend_roles": ["sales"],
        "owner": {
            "name": "bob", "backend_roles": ["hr"], "roles": ["writer"], "custom_attribute_names": [],
        },
        "created_time": 5, "last_updated_time": 5,
        "configuration": {
            "index_prefix": "default", "llm_id": "l", "embedding_model_type": "SPARSE_ENCODING",
            "embedding_model_id": "s", "embedding_dimension": null, "max_infer_size": 5,
            "strategies": [{
                "id": "summary_0a1b2c3d", "enabled": true, "type": "SUMMARY",
                "namespace": ["session_id"],
            }],
            "disable_history": false, "disable_session": false, "use_system_index": true,
        },
    });
    let kept = new.document(Some(&owner), 5);
    assert_eq!(kept, expected);
    assert_eq!(show(&kept), expected);
    assert_eq!(config(&kept), Ok(new.config));
}

#[test]
fn what_nobody_said_is_not_shown() {
    let mut kept = document(&json!({"name": 7, "backend_roles": []}));
    kept["other"] = json!(1);
    let shown = show(&kept);
    let names: Vec<_> = shown.as_object().expect("fields").keys().collect();
    assert_eq!(
        names,
        ["configuration", "created_time", "last_updated_time", "name"]
    );
    assert_eq!(shown["name"], "7");
}

#[rstest]
#[case::no_name(json!({}), "illegal_argument_exception", "name is null")]
#[case::an_id_of_the_cluster(
    json!({"name": "a", "memory_container_id": "_a"}), "illegal_argument_exception",
    "memory container id must not start with '_'"
)]
#[case::an_empty_role(
    json!({"name": "a", "backend_roles": [" "]}), "parse_exception",
    "Backend role cannot be empty or blank"
)]
#[case::two_words(
    json!({"name": "a", "backend_roles": ["a b"]}), "parse_exception",
    "Backend role contains invalid characters. Only alphanumeric characters and :+=,.@-_/ are allowed: a b"
)]
fn a_container_that_cannot_be(
    #[case] body: Value,
    #[case] kind: &'static str,
    #[case] reason: &str,
) {
    assert_eq!(read(&body), Err((400, kind, reason.to_owned())));
}

#[rstest]
#[case::as_long_as_it_can_be(128, true)]
#[case::longer(129, false)]
fn a_role_has_a_length(#[case] length: usize, #[case] expected: bool) {
    let body = json!({"name": "a", "backend_roles": ["é".repeat(length)]});
    assert_eq!(read(&body).is_ok(), expected);
}

#[test]
fn a_change_names_only_what_changes() {
    let kept = document(&json!({"name": "a"}));
    let body = json!({"description": "new", "backend_roles": ["x"], "owner": "eve"});
    let (part, config) = change(&kept, &body, 9, &random).expect("a change");
    let expected = json!({"description": "new", "backend_roles": ["x"], "last_updated_time": 9});
    assert_eq!(Value::from(part), expected);
    assert_eq!(config, None);
}

#[test]
fn a_changed_configuration_is_whole() {
    let kept = document(&json!({"name": "a", "configuration": {"index_prefix": "mem"}}));
    let body = json!({"configuration": {"llm_id": "l"}});
    let (part, config) = change(&kept, &body, 9, &random).expect("a change");
    assert_eq!(part["configuration"]["index_prefix"], "mem");
    assert_eq!(part["configuration"]["llm_id"], "l");
    assert_eq!(
        config.map(|config| config.show()),
        Some(part["configuration"].clone())
    );
}
