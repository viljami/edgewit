//! What a request makes of its template. The compat tests (`search_templates.rs`) have what is refused.

use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::scripts::{MAX_BYTES, StoredScript};

fn scripts() -> (tempfile::TempDir, Scripts) {
    let dir = tempfile::tempdir().unwrap();
    let scripts = Scripts::new(dir.path());
    let body = br#"{"script": {"lang": "mustache", "source": "{\"size\": {{n}}}"}}"#;
    let script = StoredScript::parse("sized", body).unwrap();
    scripts.put("sized", script).unwrap();
    (dir, scripts)
}

fn search(body: &Value) -> Result<Value, IndexError> {
    let (_dir, scripts) = scripts();
    let text = TemplateRequest::parse(&body.to_string())?.search(&scripts)?;
    Ok(serde_json::from_str(&text).unwrap())
}

#[rstest]
#[case::text(json!({"source": "{\"size\": {{n}}}", "params": {"n": 3}}), json!({"size": 3}))]
#[case::object(json!({"source": {"size": "{{n}}"}, "params": {"n": 3}}), json!({"size": "3"}))]
#[case::stored(json!({"id": "sized", "params": {"n": 3}}), json!({"size": 3}))]
#[case::the_last_of_two(json!({"source": "{\"size\": {{n}}}", "id": "sized", "params": {"n": 4}}), json!({"size": 4}))]
#[case::explained(json!({"source": {"size": 1}, "explain": true}), json!({"size": 1, "explain": true}))]
#[case::profiled(json!({"source": {"size": 1}, "profile": "true"}), json!({"size": 1, "profile": true}))]
#[case::neither(
    json!({"source": {"size": 1, "explain": true, "profile": true}, "explain": "false"}),
    json!({"size": 1})
)]
fn a_template_makes_a_search(#[case] body: Value, #[case] expected: Value) {
    assert_eq!(search(&body), Ok(expected));
}

/// The model is asked, and the document is read, on the way of the search to its indices.
#[rstest]
#[case::model(json!({"neural": {"v": {"query_text": "x", "model_id": "m"}}}))]
#[case::model_of_the_field(json!({"neural": {"f": {"query_text": "x"}}}))]
#[case::words(json!({"neural_sparse": {"v": {"query_text": "x", "model_id": "m"}}}))]
#[case::terms_of_a_document(json!({"terms": {"k": {"index": "i", "id": "1", "path": "k"}}}))]
fn what_a_query_still_needs_is_no_error(#[case] query: Value) {
    let body = json!({"query": {"bool": {"must": [query]}}});
    assert_eq!(search(&json!({"source": body})), Ok(body));
}

#[test]
fn a_named_script_replaces_that_of_the_body() {
    let (_dir, scripts) = scripts();
    let body = r#"{"source": "no", "params": {"n": 1}}"#;
    let request = TemplateRequest::parse(body).unwrap().of_stored("sized");
    assert_eq!(request.render(&scripts).unwrap(), r#"{"size": 1}"#);
}

#[test]
fn a_template_in_a_request_has_a_longest_size() {
    let sized = |bytes| search(&json!({"source": format!("{{}}{}", " ".repeat(bytes - 2))}));
    assert_eq!(sized(MAX_BYTES), Ok(json!({})));
    let error = sized(MAX_BYTES + 1).unwrap_err();
    let reason = "exceeded max allowed inline script size in bytes [65535] with size [65536] for script [{}  ";
    assert!(error.reason.starts_with(reason), "{}", &error.reason[..120]);
}

#[test]
fn a_request_without_a_template_renders_nothing() {
    let (_dir, scripts) = scripts();
    let request = TemplateRequest::parse("{}").unwrap();
    assert!(!request.has_script());
    assert_eq!(request.render(&scripts).unwrap(), "");
}
