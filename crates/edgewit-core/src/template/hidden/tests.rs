//! What OpenSearch 3.10.1 does with templates that match every index, asserted here because such a template would
//! reach the indices of every other compatibility test.

use rstest::rstest;
use serde_json::{Value, json};

use super::{IndexTemplate, Templates, asked, check_component};
use crate::template::{component, parse};

fn template(body: &Value) -> IndexTemplate {
    parse("t", body.to_string().as_bytes()).unwrap()
}

#[test]
fn a_hidden_index_gets_no_global_template() {
    let dir = tempfile::tempdir().unwrap();
    let templates = Templates::new(dir.path());
    let own = json!({"index_patterns": ["logs-*"], "priority": 1});
    let global = json!({"index_patterns": ["*"], "priority": 2});
    templates.put("own", template(&own), false).unwrap();
    templates.put("global", template(&global), false).unwrap();
    let priority = |name: &str, hidden: bool| {
        let found = templates.matching(name, hidden).unwrap();
        found.and_then(|(_, template)| template.priority)
    };

    assert_eq!(priority("logs-1", false), Some(2));
    assert_eq!(priority("logs-1", true), Some(1));
    assert_eq!(priority("metrics-1", true), None);
}

#[rstest]
#[case::flat(r#"{"settings":{"index.hidden":true}}"#, true)]
#[case::nested(r#"{"settings":{"index":{"hidden":"true"}}}"#, true)]
#[case::short(r#"{"settings":{"hidden":true}}"#, true)]
#[case::shown(r#"{"settings":{"hidden":false}}"#, false)]
#[case::unset(r#"{"settings":{}}"#, false)]
#[case::no_body("", false)]
fn a_create_body_asks_for_a_hidden_index(#[case] body: &str, #[case] hidden: bool) {
    assert_eq!(asked(body.as_bytes()), hidden);
}

#[test]
fn a_component_may_not_come_to_hide_every_index() {
    let dir = tempfile::tempdir().unwrap();
    let templates = Templates::new(dir.path());
    for (name, pattern, part, priority) in [
        ("global", "*", "used", 1),
        ("other", "*", "unused", 2),
        ("own", "logs-*", "used", 3),
    ] {
        let body =
            json!({"index_patterns": [pattern], "composed_of": [part], "priority": priority});
        templates.put(name, template(&body), false).unwrap();
    }
    let hides = json!({"template": {"settings": {"index.hidden": true}}}).to_string();
    let hides = component::parse("used", hides.as_bytes()).unwrap();

    let refusal = check_component("used", &hides, &templates).unwrap_err();

    assert_eq!(
        refusal.reason,
        "cannot update component template [used] because the following global templates would resolve to specifying \
         the [index.hidden] setting: [global]"
    );
    check_component("free", &hides, &templates).unwrap();
}
