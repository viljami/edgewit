use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{MappingUpdate, Mappings, shown_parents};

#[fixture]
fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "j": {"type": "join", "relations": {"question": ["answer", "comment"], "answer": "vote"}},
        "k": {"type": "keyword"},
    }}))
    .unwrap()
}

#[rstest]
#[case::child("comment", Some("question"))]
#[case::child_and_parent("answer", Some("question"))]
#[case::grandchild("vote", Some("answer"))]
#[case::only_a_parent("question", None)]
#[case::unknown("other", None)]
fn a_child_has_one_parent(mappings: Mappings, #[case] name: &str, #[case] parent: Option<&str>) {
    assert_eq!(mappings.join().unwrap().parent_of(name), parent);
}

#[rstest]
fn each_parent_has_a_hidden_field(mappings: Mappings) {
    let join = mappings.join().unwrap();

    assert_eq!(join.ids("answer"), "j#answer");
    for (path, is_hidden, is_joined) in [
        ("j", false, true),
        ("j#question", true, true),
        ("j#answer", true, true),
        ("j#vote", false, false),
        ("k", false, false),
    ] {
        assert_eq!(mappings.is_join_parent(path), is_hidden, "{path}");
        assert_eq!(mappings.is_joined(path), is_joined, "{path}");
    }
    assert!(!mappings.hides("j#answer"));
    assert!(mappings.hides("j#vote"));
    assert!(mappings.join_at("j").is_some());
    assert!(mappings.join_at("k").is_none());
}

#[test]
fn only_a_join_field_shows_parents() {
    let relations = json!({"a": "b", "b": "c"});

    let join = shown_parents("j", &json!({"type": "join", "relations": relations}));
    let other = shown_parents("j", &json!({"type": "keyword", "relations": relations}));

    assert_eq!(join, ["j#a", "j#b"]);
    assert_eq!(other, Vec::<String>::new());
}

/// A mapping as it is read back when the node starts.
#[rstest]
fn a_stored_mapping_keeps_the_hidden_fields(mappings: Mappings) {
    let stored = serde_json::to_string(&mappings).unwrap();

    let read: Mappings = serde_json::from_str(&stored).unwrap();

    assert_eq!(read.join(), mappings.join());
    assert!(read.is_join_parent("j#answer"));
}

fn join(options: &Value) -> Value {
    let mut field = options.clone();
    field["type"] = json!("join");
    json!({"properties": {"j": field}})
}

#[rstest]
#[case::two_parents(json!({"relations": {"a": "c", "b": ["c", "d"]}}), "cannot have multiple parents")]
#[case::no_relations_at_all(json!({"relations": null}), "\"node\" is null")]
#[case::another_type(json!({"relations": "a"}), "relations should be a hash")]
#[case::no_flag(json!({"eager_global_ordinals": "yes"}), "Could not convert [eager_global_ordinals] to boolean")]
#[case::an_unknown_parameter(json!({"store": true}), "store")]
fn a_wrong_definition_is_refused(#[case] options: Value, #[case] why: &str) {
    let error = Mappings::parse(&join(&options)).unwrap_err();

    assert!(error.reason.contains(why), "{}", error.reason);
}

#[rstest]
#[case::another_child(json!({"question": ["answer", "comment", "note"], "answer": "vote"}), None)]
#[case::another_level(json!({"question": ["answer", "comment"], "answer": "vote", "vote": "flag"}), Some("cannot create parent [vote] from an existing child"))]
#[case::another_family(json!({"question": ["answer", "comment"], "answer": "vote", "shop": "sale"}), None)]
#[case::a_parent_less(json!({"question": ["answer", "comment"]}), Some("cannot remove parent [answer]"))]
#[case::a_child_less(json!({"question": "answer", "answer": "vote"}), Some("cannot remove child [comment]"))]
#[case::turned_around(json!({"question": ["answer", "comment"], "answer": "vote", "shop": "question"}), Some("cannot create child [question] from an existing parent"))]
fn an_update_may_only_add_relations(
    mut mappings: Mappings,
    #[case] relations: Value,
    #[case] why: Option<&str>,
) {
    let update = MappingUpdate::parse(&join(&json!({"relations": relations}))).unwrap();

    let refused = mappings.merge(&update).err().map(|error| error.reason);

    assert_eq!(refused.is_some(), why.is_some(), "{refused:?}");
    assert!(
        refused
            .unwrap_or_default()
            .contains(why.unwrap_or_default())
    );
}
