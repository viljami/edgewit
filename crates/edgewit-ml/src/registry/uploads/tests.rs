use rstest::rstest;

use super::*;

fn at(now: i64) -> At<'static> {
    At {
        now,
        node: "n",
        new_id: &|| Ok("new".to_owned()),
    }
}

/// The model `m`, with `changes`.
fn meta(changes: &Value) -> Value {
    let mut body = json!({
        "name": "m", "model_id": "m", "version": "1", "model_format": "ONNX", "function_name": "text_embedding",
        "model_content_hash_value": "ab", "model_content_size_in_bytes": 4, "total_chunks": 2,
        "model_config": {
            "model_type": "bert", "embedding_dimension": 2, "framework_type": "sentence_transformers",
        },
    });
    for (name, value) in changes.as_object().unwrap() {
        body[name] = value.clone();
    }
    body
}

fn registry() -> Registry {
    let mut registry = Registry::default();
    let wanted = Registration::announced(&meta(&json!({}))).unwrap();
    let made = registry.announce(wanted, at(1));
    assert_eq!(made, Ok(json!({"model_id": "m", "status": "CREATED"})));
    registry
}

#[test]
fn a_model_is_registered_with_its_last_chunk() {
    let mut registry = registry();
    let shown = registry.model("m").unwrap().show();
    assert_eq!(
        (
            &shown["model_state"],
            &shown["total_chunks"],
            &shown["model_content_size_in_bytes"]
        ),
        (&json!("REGISTERING"), &json!(2), &json!(4))
    );
    assert_eq!(registry.check_chunk("m", 0, 1), Ok(false));
    assert_eq!(registry.check_chunk("m", 1, 10_000_000), Ok(true));
    registry.uploaded("m", at(5)).unwrap();
    let model = registry.model("m").unwrap();
    assert_eq!(
        (model.model_state, model.last_updated_time),
        (State::Registered, 5)
    );
    // The last chunk again changes nothing.
    registry.uploaded("m", at(9)).unwrap();
    assert_eq!(registry.model("m").unwrap().last_updated_time, 5);
}

#[rstest]
#[case::beyond("m", 2, 1, "Chunk number exceeds total chunks")]
#[case::empty("m", 0, 0, "Chunk size either 0 or null")]
#[case::large("m", 0, 10_000_001, "Chunk size exceeds 10MB")]
#[case::no_model("nope", 0, 1, "Failed to find model")]
fn a_chunk_that_does_not_fit_is_refused(
    #[case] id: &str,
    #[case] number: u32,
    #[case] size: usize,
    #[case] reason: &str,
) {
    let refusal = registry().check_chunk(id, number, size).unwrap_err();
    assert_eq!((refusal.status, refusal.reason.as_str()), (500, reason));
    let of_model = "m_l_resource_not_found_exception";
    let kind = if id == "m" { "exception" } else { of_model };
    assert_eq!(refusal.kind, kind);
}

#[test]
fn a_model_with_an_address_takes_no_chunks() {
    let mut registry = Registry::default();
    let body = meta(&json!({"url": "https://x/m.zip"}));
    let wanted = Registration::read(&body).unwrap();
    registry.add(wanted, false, at(1)).unwrap();
    let refusal = registry.check_chunk("m", 0, 1).unwrap_err();
    assert_eq!(refusal.status, 400);
}

#[rstest]
#[case::hash("model_content_hash_value", "model content hash value is null")]
#[case::config("model_config", "model config is null")]
#[case::chunks("total_chunks", "total chunks field is null")]
#[case::format("model_format", "model format is null")]
#[case::name("name", "model name is null")]
fn what_is_missing_is_named(#[case] name: &str, #[case] reason: &str) {
    let refusal = Registration::announced(&meta(&json!({name: null}))).unwrap_err();
    assert_eq!((refusal.status, refusal.reason.as_str()), (400, reason));
}

#[test]
fn a_model_behind_a_connector_has_no_chunks() {
    let body = json!({"name": "m", "function_name": "remote", "connector_id": "c"});
    let refusal = Registration::announced(&body).unwrap_err();
    assert_eq!(refusal.status, 400);
    let refusal = Registration::announced(&meta(&json!({"total_chunks": "x"}))).unwrap_err();
    assert!(refusal.reason.contains("total_chunks"), "{refusal:?}");
}
