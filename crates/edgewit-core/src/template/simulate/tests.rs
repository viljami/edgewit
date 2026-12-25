use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{Asked, simulate};
use crate::{
    error::IndexError,
    template::{IndexTemplate, Templates, component, legacy::LegacyTemplates, parse},
};

struct Stored {
    templates: Templates,
    components: Templates,
    legacy: LegacyTemplates,
    _dir: tempfile::TempDir,
}

fn template(body: &Value) -> IndexTemplate {
    parse("t", body.to_string().as_bytes()).unwrap()
}

/// `low` and `high` for `logs-*`, an `old` legacy one and a `part`.
#[fixture]
fn stored() -> Stored {
    let dir = tempfile::tempdir().unwrap();
    let stored = Stored {
        templates: Templates::new(dir.path()),
        components: Templates::components(dir.path()),
        legacy: LegacyTemplates::new(dir.path()),
        _dir: dir,
    };
    let high = json!({"index_patterns": ["logs-*"], "priority": 5, "composed_of": ["part"], "template": {
        "settings": {"number_of_shards": 2}, "aliases": {"all-{index}": {}},
    }});
    let low = json!({"index_patterns": ["logs-a*"], "priority": 1});
    let apart = json!({"index_patterns": ["metrics-*"]});
    for (name, body) in [("high", high), ("low", low), ("apart", apart)] {
        stored.templates.put(name, template(&body), true).unwrap();
    }
    let part = json!({"template": {"mappings": {"dynamic": false, "properties": {"a": {"type": "long"}}}}});
    let part = component::parse("part", part.to_string().as_bytes()).unwrap();
    stored.components.put("part", part, true).unwrap();
    stored
}

fn asked(stored: &Stored, asked: Asked) -> Result<Option<Value>, IndexError> {
    simulate(asked, &stored.templates, &stored.components, &stored.legacy)
}

/// The names of the other templates that an answer lists.
fn others(answer: &Value) -> Vec<&str> {
    let others = answer["overlapping"].as_array().unwrap().iter();
    others
        .map(|other| other["name"].as_str().unwrap())
        .collect()
}

#[rstest]
fn an_index_gets_the_highest_template_with_its_parts(stored: Stored) {
    let found = asked(&stored, Asked::Index("logs-a".to_owned(), None)).unwrap();
    let expected = json!({
        "template": {
            "settings": {"index": {"number_of_shards": "2"}}, "aliases": {"all-logs-a": {}},
            "mappings": {"dynamic": "false", "properties": {"a": {"type": "long"}}},
        },
        "overlapping": [{"name": "low", "index_patterns": ["logs-a*"]}],
    });
    assert_eq!(found, Some(expected));
}

#[rstest]
fn an_index_that_no_template_matches_gets_nothing(stored: Stored) {
    let found = asked(&stored, Asked::Index("other".to_owned(), None)).unwrap();
    assert_eq!(found, None);
}

#[rstest]
#[case::wins(9, &["high", "low"], json!({}))]
#[case::loses(3, &["low", "new"], json!({"index": {"number_of_shards": "2"}}))]
fn a_given_template_competes(
    stored: Stored,
    #[case] priority: u64,
    #[case] overlapping: &[&str],
    #[case] settings: Value,
) {
    let body = json!({"index_patterns": ["logs-a*"], "priority": priority});
    let given = ("new".to_owned(), template(&body));
    let found = asked(&stored, Asked::Index("logs-a".to_owned(), Some(given)));
    let found = found.unwrap().unwrap();
    assert_eq!(others(&found), overlapping);
    assert_eq!(found["template"]["settings"], settings);
}

/// A template given by name stands in the place of the stored one, and none is stored.
#[rstest]
fn a_given_template_replaces_a_stored_one(stored: Stored) {
    let body = json!({"index_patterns": ["metrics-*"], "priority": 5});
    let given = Asked::Given("high".to_owned(), template(&body));
    let found = asked(&stored, given).unwrap().unwrap();
    assert_eq!(others(&found), ["apart"]);
    let kept = asked(&stored, Asked::Stored("high".to_owned())).unwrap();
    assert_eq!(others(&kept.unwrap()), ["low"]);
}

#[rstest]
fn a_template_that_is_not_stored(stored: Stored) {
    let refused = asked(&stored, Asked::Stored("none".to_owned())).unwrap_err();
    let reason = "unable to simulate template [none] that does not exist";
    assert_eq!(refused.reason, reason);
}

#[rstest]
fn a_given_template_with_the_priority_of_another(stored: Stored) {
    let body = json!({"index_patterns": ["logs-*"], "priority": 5});
    let given = Asked::Given("new".to_owned(), template(&body));
    let refused = asked(&stored, given).unwrap_err();
    assert!(
        refused.reason.contains("same priority [5]"),
        "{}",
        refused.reason
    );
}
