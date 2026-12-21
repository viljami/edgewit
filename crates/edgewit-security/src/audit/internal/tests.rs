use serde_json::json;

use super::{SECURITY_INDEX, changed, redact};

const HASH: &str = "$2b$04$kvQPRrRp1LwUqzrRiFrPM.sKVcgLzfN4eU9FDAxiVI6CkPnOvOefS";

#[test]
fn only_changed_types_are_documents() {
    let before = json!({"roles": {"a": {"x": 1}}, "rolesmapping": {}});
    let after = json!({"roles": {"a": {"x": 2}}, "rolesmapping": {}});
    assert_eq!(
        changed(&before, &after),
        [(
            "roles".to_owned(),
            r#"{"_meta":{"type":"roles","config_version":2},"a":{"x":1}}"#.to_owned(),
            r#"{"_meta":{"type":"roles","config_version":2},"a":{"x":2}}"#.to_owned(),
        )]
    );
}

#[test]
fn password_hashes_of_internal_users_are_hidden() {
    let text = format!(r#"{{"alice":{{"hash":"{HASH}"}}}}"#);
    assert_eq!(
        redact(SECURITY_INDEX, "internalusers", text.clone()),
        r#"{"alice":{"hash":"__HASH__"}}"#
    );
    assert_eq!(redact(SECURITY_INDEX, "roles", text.clone()), text);
    assert_eq!(redact("users", "internalusers", text.clone()), text);
}
