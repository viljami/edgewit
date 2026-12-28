use super::*;
use crate::{model::Registration, registry::At};

/// One with the model `m`, whose function is `function`.
fn registry(function: &str) -> Registry {
    let mut registry = Registry::default();
    let body = match function {
        "remote" => {
            json!({"name": "c", "version": 1, "protocol": "http", "credential": {"key": "test-token"}, "actions": [
                {"action_type": "predict", "method": "POST", "url": "https://x/"},
            ]})
        }
        _ => Value::Null,
    };
    let model = json!({"name": "m", "model_id": "m", "function_name": function, "connector": body,
        "model_format": "ONNX", "url": "https://x/m.zip", "model_config": {
            "model_type": "bert", "embedding_dimension": 3, "framework_type": "huggingface_transformers",
        }, "rate_limiter": {"limit": "9", "unit": "DAYS"}});
    let at = At {
        now: 1,
        node: "n",
        new_id: &|| Ok("new".to_owned()),
    };
    if function == "remote" {
        let made = registry.register(&model, false, at, &|_| Ok(()));
        made.unwrap();
    } else {
        let wanted = Registration::read(&model).unwrap();
        registry.add(wanted, false, at).unwrap();
    }
    registry
}

fn users(user: &str, limit: &str) -> Value {
    json!({"user_rate_limiter": {user: {"limit": limit, "unit": "HOURS"}}})
}

fn enabled(registry: &Registry) -> Option<bool> {
    registry.model("m").unwrap().is_controller_enabled
}

#[test]
fn a_controller_is_made_changed_and_removed() {
    let mut registry = registry("remote");
    let unused = registry.controller("m").unwrap_err();
    assert_eq!(
        (unused.status, unused.reason.as_str()),
        (404, "Failed to find model controller")
    );
    assert_eq!(enabled(&registry), None);
    let made = registry.create_controller("m", &users("ada", "1"));
    assert_eq!(made, Ok(json!({"model_id": "m", "status": "CREATED"})));
    assert_eq!(enabled(&registry), Some(true));
    let made = registry.create_controller("m", &users("bob", "2"));
    assert_eq!(made, Ok(json!({"model_id": "m", "status": "UPDATED"})));
    let changed = registry.update_controller("m", &users("cy", "3")).unwrap();
    assert_eq!(
        (&changed["_index"], &changed["result"]),
        (&json!(CONTROLLERS), &json!("updated"))
    );
    let kept = &registry.controller("m").unwrap().user_rate_limiter;
    assert_eq!(kept.keys().collect::<Vec<_>>(), ["bob", "cy"]);
    let gone = registry.delete_controller("m").unwrap();
    assert_eq!(gone["result"], "deleted");
    assert_eq!(enabled(&registry), Some(false));
    let missing = registry.controller("m").unwrap_err();
    assert_eq!(
        missing.reason,
        "Failed to find model controller with the provided model ID"
    );
    assert_eq!(registry.delete_controller("m").unwrap_err().status, 404);
}

#[test]
fn only_a_model_that_is_there_has_a_controller() {
    let mut registry = registry("remote");
    let body = users("ada", "1");
    for refused in [
        registry.create_controller("nope", &body),
        registry.update_controller("nope", &body),
    ] {
        let refusal = refused.unwrap_err();
        assert_eq!(refusal.status, 404);
        assert!(refusal.reason.starts_with("Failed to find model to create"));
    }
    let refusal = registry.update_controller("m", &body).unwrap_err();
    assert_eq!(refusal.status, 409);
    assert!(refusal.reason.ends_with("Model ID: m"));
}

#[test]
fn only_some_functions_have_controllers() {
    let body = users("ada", "1");
    assert!(
        registry("text_embedding")
            .create_controller("m", &body)
            .is_ok()
    );
    let refusal = registry("sparse_encoding").create_controller("m", &body);
    let refusal = refusal.unwrap_err();
    assert_eq!(refusal.status, 403);
    assert!(refusal.reason.contains("SPARSE_ENCODING"), "{refusal:?}");
}

#[test]
fn a_model_and_its_users_have_limits() {
    let mut registry = registry("remote");
    let number = |limit: Option<&Limit>| limit.and_then(|limit| limit.limit.clone());
    registry.create_controller("m", &users("ada", "1")).unwrap();
    for (user, limit) in [(Some("ada"), Some("1")), (Some("bob"), None), (None, None)] {
        let (of_model, of_user) = registry.limits("m", user);
        assert_eq!(number(of_model).as_deref(), Some("9"));
        assert_eq!(number(of_user).as_deref(), limit);
    }
    assert_eq!(registry.limits("nope", Some("ada")), (None, None));
}

#[test]
fn a_controller_goes_with_its_model() {
    let mut registry = registry("remote");
    registry.create_controller("m", &users("ada", "1")).unwrap();
    registry.delete_model("m").unwrap();
    assert!(registry.controller("m").is_err());
}
