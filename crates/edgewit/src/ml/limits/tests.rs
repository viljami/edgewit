use edgewit_ml::model::Registration;
use serde_json::json;

use super::*;

/// One with the model `m`, which everybody together may call `all` times a day, and ada once.
fn registry(all: u32) -> Registry {
    let mut registry = Registry::default();
    let model = json!({"name": "m", "model_id": "m", "model_format": "ONNX", "url": "https://x/m.zip",
        "model_config": {"model_type": "bert", "embedding_dimension": 3, "framework_type": "sentence_transformers"},
        "rate_limiter": {"limit": all, "unit": "DAYS"}});
    let at = edgewit_ml::registry::At {
        now: 1,
        node: "n",
        new_id: &|| Ok("new".to_owned()),
    };
    let wanted = Registration::read(&model).expect("a model");
    let task = registry.accept(&wanted, at).expect("a task");
    registry.registered(&task, wanted, at).expect("a model");
    let users = json!({"user_rate_limiter": {"ada": {"limit": 1, "unit": "DAYS"}}});
    registry
        .create_controller("m", &users)
        .expect("a controller");
    registry
}

fn reasons(limits: &Limits, registry: &Registry, users: &[Option<&str>]) -> Vec<String> {
    let asked = users.iter().map(|user| {
        let model = "m";
        let user = *user;
        let refused = limits
            .check(Asking {
                registry,
                model,
                user,
            })
            .err();
        refused.map(|refusal| refusal.reason).unwrap_or_default()
    });
    asked.collect()
}

#[test]
fn a_user_is_counted_apart_from_the_others() {
    let (limits, registry) = (Limits::default(), registry(9));
    let users = [Some("ada"), Some("ada"), Some("bob"), Some("bob"), None];
    let found = reasons(&limits, &registry, &users);
    assert!(found[1].starts_with("Request is throttled at user level."));
    assert_eq!(
        [&found[0], &found[2], &found[3], &found[4]],
        ["", "", "", ""]
    );
}

#[test]
fn everybody_shares_the_limit_of_the_model() {
    let (limits, registry) = (Limits::default(), registry(2));
    let found = reasons(&limits, &registry, &[Some("bob"), None, Some("ada")]);
    assert_eq!(found, ["", "", "Request is throttled at model level."]);
}

#[test]
fn a_node_has_its_share() {
    let (limits, registry) = (Limits::default(), registry(4));
    limits.share(2);
    let found = reasons(&limits, &registry, &[None; 3]);
    assert_eq!(found, ["", "", "Request is throttled at model level."]);
}

#[test]
fn a_model_that_is_gone_is_forgotten() {
    let (limits, registry) = (Limits::default(), registry(1));
    let once = reasons(&limits, &registry, &[None, None]);
    limits.keep(&registry);
    let kept = reasons(&limits, &registry, &[None]);
    assert_eq!((once[1].is_empty(), kept[0].is_empty()), (false, false));
    limits.keep(&Registry::default());
    assert_eq!(reasons(&limits, &registry, &[None]), [""]);
}
