use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{Change, Known, Source, add, ask, failed, join, read};
use crate::{Words, entry::Entry, strategy::Strategy};

fn known(id: &str, text: &str, score: f64) -> Known {
    let document = json!({"memory": text, "created_time": 1, "strategy_id": "sem"});
    Known {
        id: id.to_owned(),
        score,
        document,
    }
}

#[test]
fn what_is_known_comes_from_a_search() {
    let hit = |id: &str, source: Value| json!({"_id": id, "_score": 0.5, "_source": source});
    let document = json!({"memory": "tea", "created_time": 1, "strategy_id": "sem"});
    let answer = json!({"hits": {"hits": [hit("a", document), hit("b", json!({"x": 1}))]}});
    assert_eq!(Known::found(answer), [known("a", "tea", 0.5)]);
    assert_eq!(Known::found(json!({})), []);
}

#[test]
fn a_fact_that_is_found_twice_is_known_once() {
    let mut all = vec![known("a", "tea", 0.5), known("b", "cat", 0.9)];
    join(
        &mut all,
        vec![
            known("a", "tea", 0.7),
            known("b", "cat", 0.1),
            known("c", "dog", 0.2),
        ],
    );
    let expected = [
        known("a", "tea", 0.7),
        known("b", "cat", 0.9),
        known("c", "dog", 0.2),
    ];
    assert_eq!(all, expected);
}

#[test]
fn a_model_compares_the_old_with_the_new() {
    let asked = ask(&["likes \"tea\"".to_owned()], &[known("a", "tea", 0.5)]);
    let expected = "Analyze the following old memories and newly extracted facts, then make memory decisions:\n```json\n{\"old_memory\":[{\"id\":\"a\",\"text\":\"tea\",\"score\":0.5}],\"retrieved_facts\":[\"likes \\\"tea\\\"\"]}\n```";
    assert_eq!(asked["user_prompt"], expected);
    assert!(asked["system_prompt"].contains("memory_decision"));
}

fn decided(decisions: &Value) -> Result<Vec<Change>, String> {
    let said = json!({"memory_decision": decisions}).to_string();
    let all = [known("a", "tea", 0.5), known("b", "cat", 0.9)];
    read(&said, &all).map_err(|refusal| refusal.reason)
}

#[rstest]
#[case::nothing(json!([{"event": "NONE", "id": "a", "text": "tea"}]), vec![])]
#[case::a_new_one(json!([{"event": "ADD", "text": "dog"}]), vec![Change::Add("dog".to_owned())])]
#[case::another_text(
    json!([{"event": "update", "id": "a", "text": "coffee", "old_memory": "tea"}]),
    vec![Change::Update(known("a", "tea", 0.5), "coffee".to_owned())]
)]
#[case::gone(json!([{"event": "DELETE", "id": "b"}]), vec![Change::Delete(known("b", "cat", 0.9))])]
#[case::one_that_it_was_not_shown(
    json!([{"event": "DELETE", "id": "z"}, {"event": "UPDATE", "id": "z", "text": "x"}]), vec![]
)]
#[case::one_that_it_changed_already(
    json!([{"event": "UPDATE", "id": "a", "text": "x"}, {"event": "DELETE", "id": "a"},
           {"event": "DELETE", "id": "b"}, {"event": "UPDATE", "id": "b", "text": "x"}]),
    vec![Change::Update(known("a", "tea", 0.5), "x".to_owned()), Change::Delete(known("b", "cat", 0.9))]
)]
fn a_model_decides(#[case] decisions: Value, #[case] expected: Vec<Change>) {
    assert_eq!(decided(&decisions), Ok(expected));
}

#[rstest]
#[case::something_else(json!([{"event": "zz", "text": "x"}]), "The model decided on [ZZ]")]
#[case::to_add_nothing(json!([{"event": "ADD"}]), "The model decided to add nothing")]
#[case::to_change_to_nothing(
    json!([{"event": "UPDATE", "id": "a"}]), "The model decided on an update to nothing"
)]
#[case::on_a_text(json!(["x"]), "The model decided on no object")]
#[case::no_list(json!("x"), "The model did not answer with [memory_decision]")]
fn a_model_decides_on_what_cannot_be(#[case] decisions: Value, #[case] reason: &str) {
    assert_eq!(decided(&decisions), Err(reason.to_owned()));
}

struct Given {
    strategy: Strategy,
    space: Words,
    entry: Entry,
}

#[fixture]
fn given() -> Given {
    let strategy = json!({"id": "sem", "type": "SEMANTIC", "namespace": ["user"]});
    let namespace = json!({"user": "bob", "session_id": "s"});
    Given {
        strategy: Strategy::read(&strategy).expect("a strategy"),
        space: Words::from([("user".to_owned(), "bob".to_owned())]),
        entry: Entry::read(&json!({"namespace": namespace, "tags": {"t": "1"}})).expect("an entry"),
    }
}

impl Given {
    fn source(&self) -> Source<'_> {
        Source {
            container: "box",
            owner: Some("bob"),
            strategy: &self.strategy,
            space: &self.space,
            entry: &self.entry,
        }
    }
}

fn lines(text: &str) -> Vec<Value> {
    assert!(text.ends_with('\n'));
    let lines = text.lines();
    lines
        .map(|line| serde_json::from_str(line).expect("JSON"))
        .collect()
}

fn changes() -> Vec<Change> {
    let mut changes = add(vec!["dog".to_owned()]);
    changes.push(Change::Update(known("a", "tea", 0.5), "coffee".to_owned()));
    changes.push(Change::Delete(known("b", "cat", 0.9)));
    changes
}

#[rstest]
fn changes_are_made(given: Given) {
    let expected = [
        json!({"index": {}}),
        json!({
            "memory": "dog", "strategy_id": "sem", "strategy_type": "SEMANTIC", "owner_id": "bob",
            "memory_container_id": "box", "namespace": {"user": "bob"}, "namespace_size": 1,
            "tags": {"t": "1"}, "created_time": 7, "last_updated_time": 7,
        }),
        json!({"index": {"_id": "a"}}),
        json!({"memory": "coffee", "created_time": 1, "strategy_id": "sem", "last_updated_time": 7}),
        json!({"delete": {"_id": "b"}}),
    ];
    assert_eq!(lines(&given.source().bulk(&changes(), 7)), expected);
}

#[rstest]
fn changes_are_remembered(given: Given) {
    let made = json!({"items": [
        {"index": {"_id": "n"}}, {"index": {"_id": "a"}}, {"delete": {"_id": "b"}},
    ]});
    let kept = |id: &str, action: &str| {
        json!({
            "memory_id": id, "action": action, "owner_id": "bob", "memory_container_id": "box",
            "namespace": {"user": "bob"}, "namespace_size": 1, "tags": {"t": "1"}, "created_time": 7,
        })
    };
    let mut expected = [kept("n", "ADD"), kept("a", "UPDATE"), kept("b", "DELETE")];
    expected[0]["after"] = json!({"memory": "dog"});
    expected[1]["before"] = json!({"memory": "tea"});
    expected[1]["after"] = json!({"memory": "coffee"});
    expected[2]["before"] = json!({"memory": "cat"});
    let history = lines(&given.source().history(&changes(), &made, 7));
    let documents: Vec<_> = history.iter().skip(1).step_by(2).collect();
    assert_eq!(documents, expected.each_ref());
    assert!(
        history
            .iter()
            .step_by(2)
            .all(|line| *line == json!({"index": {}}))
    );
}

#[rstest]
fn a_change_that_failed_is_not_remembered(given: Given) {
    let made = json!({"items": [
        {"index": {"_id": "n", "error": {"reason": "full"}}}, {"index": {"_id": "a"}},
        {"delete": {"_id": "b", "error": {"reason": "later"}}},
    ]});
    let history = lines(&given.source().history(&changes(), &made, 7));
    assert_eq!(history.len(), 2);
    assert_eq!(history[1]["memory_id"], "a");
    assert_eq!(failed(&made).as_deref(), Some("full"));
    assert_eq!(failed(&json!({"items": [{"index": {"_id": "a"}}]})), None);
}

#[rstest]
fn a_failure_is_remembered(mut given: Given) {
    given.entry.tags.clear();
    let mut source = given.source();
    source.owner = None;
    let expected = json!({
        "error": "why", "memory_container_id": "box", "namespace": {"user": "bob"},
        "namespace_size": 1, "created_time": 7,
    });
    assert_eq!(source.failure("why", 7), expected);
}
