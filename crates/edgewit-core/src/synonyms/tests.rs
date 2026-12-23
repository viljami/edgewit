use rstest::rstest;
use serde_json::json;

use super::{FILE, MAX_NAME_BYTES, MAX_RULES, PARAM, Rule, Sets, fill};
use crate::{analysis::params::Params, error::IndexError};

fn rule(id: &str, synonyms: &str) -> Rule {
    Rule::new(id, synonyms).unwrap()
}

/// A set `s` with as many rules as it can have.
fn full() -> Sets {
    let rules = (0..MAX_RULES).map(|id| rule(&id.to_string(), "a, b"));
    let mut sets = Sets::default();
    sets.put("s", rules.collect()).unwrap();
    sets
}

#[test]
fn a_set_has_at_most_10_000_rules() {
    let refused = Err(IndexError::illegal_argument(
        "the synonyms set [s] can have at most 10000 rules, got 10001",
    ));
    let mut sets = full();

    assert_eq!(sets.put_rule("s", rule("one more", "a, b")), refused);
    assert_eq!(sets.put_rule("s", rule("9999", "c, d")), Ok(false));
    assert_eq!(sets.rule("s", "9999").unwrap().synonyms, "c, d");
    let mut rules = sets.get("s").unwrap().to_vec();
    rules.push(rule("one more", "a, b"));
    assert_eq!(sets.put("s", rules), refused);
}

#[test]
fn an_id_is_there_once() {
    let rules = vec![rule("a", "x, y"), rule("b", "x, y"), rule("a", "z, y")];

    assert_eq!(
        Sets::default().put("s", rules),
        Err(IndexError::illegal_argument(
            "the synonyms set [s] has the rule [a] more than once"
        ))
    );
}

#[rstest]
#[case::empty(" ", "must not be empty")]
#[case::long(&"x".repeat(MAX_NAME_BYTES + 1), "must not be longer than 255 bytes, got 256")]
fn a_bad_name(#[case] name: &str, #[case] why: &str) {
    assert_eq!(
        Sets::default().put(name, Vec::new()),
        Err(IndexError::illegal_argument(format!(
            "a synonyms set's name {why}"
        )))
    );
    assert_eq!(
        Rule::new(name, "a, b"),
        Err(IndexError::illegal_argument(format!(
            "a synonym rule's id {why}"
        )))
    );
}

#[test]
fn the_longest_name() {
    let name = "x".repeat(MAX_NAME_BYTES);

    assert_eq!(Sets::default().put(&name, Vec::new()), Ok(true));
}

#[test]
fn sets_come_back_from_their_file() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(Sets::load(dir.path()).unwrap(), Sets::default());
    let mut sets = Sets::default();
    sets.put("s", vec![rule("b", "x, y"), rule("a", "z => y")])
        .unwrap();

    sets.save(dir.path()).unwrap();

    assert_eq!(Sets::load(dir.path()).unwrap(), sets);
    let written = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
    assert_eq!(
        written,
        r#"{"s":[{"id":"b","synonyms":"x, y"},{"id":"a","synonyms":"z => y"}]}"#
    );
    std::fs::write(dir.path().join(FILE), "{").unwrap();
    assert!(Sets::load(dir.path()).is_err(), "no JSON");
    std::fs::remove_file(dir.path().join(FILE)).unwrap();
    std::fs::create_dir(dir.path().join(FILE)).unwrap();
    assert!(Sets::load(dir.path()).is_err(), "no file");
}

fn params(settings: &serde_json::Value) -> Params {
    Params::new(settings.as_object().unwrap())
}

/// A set that is gone has no rules: the index still opens.
#[rstest]
#[case::set("s", json!(["x, y"]))]
#[case::no_set("gone", json!([]))]
fn a_filter_gets_the_rules_of_its_set(#[case] name: &str, #[case] rules: serde_json::Value) {
    let mut sets = Sets::default();
    sets.put("s", vec![rule("a", "x, y")]).unwrap();
    let mut filled = params(&json!({"type": "synonym", PARAM: name}));

    fill(Some(&sets), &mut filled).unwrap();

    assert_eq!(
        filled,
        params(&json!({"type": "synonym", "synonyms": rules, "updateable": true}))
    );
}
