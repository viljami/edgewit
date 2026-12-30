//! What a stored script is and how it is kept. The compat tests (`stored_scripts.rs`) have what is refused.

use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn parsed(script: &Value) -> Result<StoredScript, IndexError> {
    StoredScript::parse("s", json!({"script": script}).to_string().as_bytes())
}

fn stored(source: &str) -> StoredScript {
    parsed(&json!({"lang": "mustache", "source": source})).unwrap()
}

fn rendered(options: &Value) -> Result<String, IndexError> {
    let script = json!({"lang": "mustache", "source": "{{v}}", "options": options});
    let template = parsed(&script)?.template()?;
    template.render(&json!({"v": "a \"b\""}), crate::mustache::Limits::SEARCH)
}

#[test]
fn a_source_can_be_an_object() {
    let body = r#"{"script": {"source": {"size": "{{n}}", "min_score": 1.5}, "lang": "mustache"}}"#;
    let script = StoredScript::parse("s", body.as_bytes());
    let expected = json!({
        "lang": "mustache",
        "source": "{\"size\":\"{{n}}\",\"min_score\":1.5}",
        "options": {"content_type": "application/json; charset=UTF-8"},
    });
    assert_eq!(json!(script.unwrap()), expected);
}

#[test]
fn a_body_without_a_script_stores_an_empty_one() {
    let script = StoredScript::parse("s", b"{}").unwrap();
    assert_eq!(json!(script), json!({"lang": "mustache", "source": ""}));
}

#[rstest]
#[case::nothing(json!({}), "a \\\"b\\\"")]
#[case::json(json!({"content_type": "application/json"}), "a \\\"b\\\"")]
#[case::json_with_charset(json!({"content_type": "application/json; charset=UTF-8"}), "a \\\"b\\\"")]
#[case::text(json!({"content_type": "text/plain"}), "a \"b\"")]
#[case::form(json!({"content_type": "application/x-www-form-urlencoded"}), "a+%22b%22")]
fn the_content_type_says_how_values_are_written(#[case] options: Value, #[case] expected: &str) {
    assert_eq!(rendered(&options).unwrap(), expected);
}

#[test]
fn an_unknown_content_type_fails_when_the_script_is_used() {
    let error = rendered(&json!({"content_type": "text/html"})).unwrap_err();
    assert_eq!(error.reason, "No encoder found for MIME type [text/html]");
    let script =
        json!({"lang": "mustache", "source": "", "options": {"content_type": "text/html"}});
    let error = parsed(&script).unwrap().check("s", "template").unwrap_err();
    assert_eq!(error.reason, "failed to parse/compile stored script [s]");
}

#[test]
fn a_template_that_parses_is_one_for_searches() {
    assert_eq!(stored("{{a}}").check("s", "template"), Ok(()));
}

#[test]
fn a_formula_is_read_for_the_uses_that_it_has() {
    let formula = |source: &str| parsed(&json!({"lang": "expression", "source": source})).unwrap();
    assert_eq!(formula("abs(a)").check("s", "score"), Ok(()));
    let cause = |source: &str, context: &str| {
        let error = formula(source).check("s", context).unwrap_err();
        let detail = error.detail.as_ref().unwrap();
        detail.caused_by.as_ref().map(|cause| cause.reason.clone())
    };
    assert_eq!(
        cause("1 +", "score").as_deref(),
        Some("unexpected end of expression")
    );
    let why = "expression engine does not know how to handle script context [update]";
    assert_eq!(cause("1", "update").as_deref(), Some(why));
}

#[test]
fn a_script_that_edgewit_does_not_run_is_refused() {
    let error = parsed(&json!({"lang": "knn", "source": "1"})).unwrap_err();
    assert_eq!(
        error.reason,
        "unable to put stored script with unsupported lang [knn]"
    );
}

#[rstest]
#[case::without_a_context("ctx.", None, None)]
#[case::for_updates("ctx.a = 1", Some("update"), None)]
#[case::for_another("ctx.a = 1", Some("painless_test"), Some("compile error"))]
#[case::not_run_here(
    "1",
    Some("context_aware_grouping"),
    Some("failed to parse/compile stored script [s]")
)]
fn a_painless_script_is_read_for_its_context(
    #[case] source: &str,
    #[case] context: Option<&str>,
    #[case] reason: Option<&str>,
) {
    let script = parsed(&json!({"lang": "painless", "source": source})).unwrap();
    let error = context.and_then(|context| script.check("s", context).err());
    assert_eq!(error.map(|error| error.reason).as_deref(), reason);
    let template = script.template().unwrap_err();
    assert!(template.reason.contains("painless"), "{}", template.reason);
}

#[test]
fn scripts_outlive_the_process_and_are_read_again_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    let (one, other) = (Scripts::new(dir.path()), Scripts::new(dir.path()));
    assert_eq!(other.get("a"), Ok(None));
    one.put("b", stored("2")).unwrap();
    one.put("a", stored("0")).unwrap();
    one.put("a", stored("1")).unwrap();

    assert_eq!(other.get("a"), Ok(None));
    other.reload();
    let all = [("a".to_owned(), stored("1")), ("b".to_owned(), stored("2"))];
    assert_eq!(other.all().unwrap(), all);
    assert_eq!(other.get("a"), Ok(Some(stored("1"))));

    other.delete("a").unwrap();
    assert_eq!(other.all().unwrap(), all[1..]);
    let error = other.delete("a").unwrap_err();
    assert_eq!(error.kind, ErrorKind::ResourceNotFoundException);
}
