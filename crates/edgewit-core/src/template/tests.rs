use rstest::rstest;
use serde_json::{Value, json};

use super::{Templates, merge, parse};
use crate::error::ErrorKind;

mod refused;

fn template(body: &Value) -> super::IndexTemplate {
    parse("t", body.to_string().as_bytes()).unwrap()
}

#[test]
fn templates_survive_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let templates = Templates::new(dir.path());
    templates
        .put(
            "logs",
            template(&json!({"index_patterns": ["logs-*"]})),
            false,
        )
        .unwrap();

    let reopened = Templates::new(dir.path());
    let found = reopened.get(None).unwrap();

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, "logs");
    assert_eq!(found[0].1.index_patterns, ["logs-*"]);
}

#[test]
fn the_highest_priority_template_applies() {
    let dir = tempfile::tempdir().unwrap();
    let templates = Templates::new(dir.path());
    let with = |priority: u64, replicas: u8| {
        template(&json!({
            "index_patterns": ["logs-*"],
            "priority": priority,
            "template": {"settings": {"number_of_replicas": replicas}},
        }))
    };
    templates.put("low", with(1, 1), false).unwrap();
    templates.put("high", with(2, 0), false).unwrap();

    let chosen = templates.matching("logs-1", false).unwrap().unwrap();

    assert_eq!(chosen.1.priority, Some(2));
    assert!(templates.matching("metrics-1", false).unwrap().is_none());
}

#[test]
fn the_create_body_wins_over_the_template() {
    let chosen = template(&json!({
        "index_patterns": ["logs-*"],
        "template": {
            "settings": {"index": {"number_of_replicas": 0, "refresh_interval": "5s"}},
            "mappings": {"properties": {"a": {"type": "long"}}},
            "aliases": {"all": {}},
        },
    }));

    let merged: Value = serde_json::from_slice(&merge(
        &chosen,
        br#"{"settings":{"refresh_interval":"1s"},"mappings":{"properties":{"b":{"type":"keyword"}}},"aliases":{"own":{}}}"#,
    ))
    .unwrap();

    assert_eq!(
        merged,
        json!({
            "settings": {"index.number_of_replicas": "0", "index.refresh_interval": "1s"},
            "mappings": {"properties": {"a": {"type": "long"}, "b": {"type": "keyword"}}},
            "aliases": {"all": {}, "own": {}},
        })
    );
}

#[test]
fn a_template_has_the_settings_of_an_index() {
    let err = parse(
        "t",
        br#"{"index_patterns":["x-*"],"template":{"settings":{"number_of_shards":1025}}}"#,
    )
    .unwrap_err();
    assert_eq!(err.kind, ErrorKind::InvalidIndexTemplateException);
}

#[test]
fn dynamic_templates_are_merged_by_name() {
    let named =
        |name: &str, field: &str| json!({ name: {"match": field, "mapping": {"type": "keyword"}} });
    let chosen = template(&json!({
        "index_patterns": ["logs-*"],
        "template": {"mappings": {"dynamic_templates": [named("a", "a"), named("b", "b")]}},
    }));
    let body = json!({"mappings": {"dynamic_templates": [named("c", "c"), named("a", "a2")]}});

    let merged: Value =
        serde_json::from_slice(&merge(&chosen, body.to_string().as_bytes())).unwrap();

    assert_eq!(
        merged["mappings"]["dynamic_templates"],
        json!([named("a", "a2"), named("b", "b"), named("c", "c")])
    );
}

/// The lists of `_source` say together what a document shows, so the last layer gives them all (ADR 0365).
#[test]
fn the_last_layer_gives_the_whole_source() {
    let chosen = template(&json!({
        "index_patterns": ["logs-*"],
        "template": {"mappings": {"_source": {"excludes": ["a"]}, "dynamic": "false"}},
    }));
    let body = json!({"mappings": {"_source": {"includes": ["b"]}}});

    let merged: Value =
        serde_json::from_slice(&merge(&chosen, body.to_string().as_bytes())).unwrap();

    assert_eq!(
        merged["mappings"],
        json!({"_source": {"includes": ["b"]}, "dynamic": "false"})
    );
}

#[rstest]
#[case::analyzer(json!({"analysis.analyzer.a.type": "x"}), "Unknown analyzer type [x] for [a]")]
#[case::order(json!({"sort.field": "n", "sort.order": "asc,desc"}), "index.sort.field:[n] index.sort.order:[asc, desc], size mismatch")]
#[case::similarity(json!({"similarity.s.type": "x"}), "Unknown Similarity type [x] for [s]")]
fn settings_that_no_index_can_have(#[case] settings: Value, #[case] reason: &str) {
    let template = template(&json!({"index_patterns": ["a"], "template": {"settings": settings}}));
    let error = super::body::check_settings(&template).unwrap_err();
    assert_eq!(error.reason, reason);
}
