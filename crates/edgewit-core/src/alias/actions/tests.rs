//! What a list of alias actions leaves of the indices and streams it names.

use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Action, apply, parse_actions};
use crate::{
    alias::Alias,
    catalog::{IndexMeta, Indices},
    data_stream::Backing,
    error::IndexError,
};

/// The indices `a` (alias `old`) and `b`, and the stream `s` of two backing indices, with the alias `all`; the second
/// has the alias `own` as well, from its template.
fn indices() -> Indices {
    let mut metas = vec![IndexMeta::new("a").unwrap(), IndexMeta::new("b").unwrap()];
    metas[0].aliases = named(&["old"]);
    for (number, aliases) in [(1, named(&["all"])), (2, named(&["all", "own"]))] {
        let mut meta = IndexMeta::new(&format!(".ds-s-{number:06}")).unwrap();
        meta.data_stream = Some(Backing {
            stream: "s".to_owned(),
            timestamp_field: "@timestamp".to_owned(),
            aliases: named(&["all"]),
        });
        meta.aliases = aliases;
        metas.push(meta);
    }
    let named = metas.into_iter().map(|meta| (meta.name.clone(), meta));
    named.collect()
}

fn named(names: &[&str]) -> BTreeMap<String, Alias> {
    let names = names.iter().map(|name| (*name).to_owned());
    names.map(|name| (name, Alias::default())).collect()
}

/// Applies `actions`; gives the names of the deleted indices.
fn run(indices: &mut Indices, actions: &Value) -> Result<Vec<String>, IndexError> {
    let body = json!({ "actions": actions }).to_string();
    let actions = parse_actions(body.as_bytes()).expect("actions");
    let deleted = apply(indices, &actions, |_| Ok(()), |_| Ok(()))?;
    Ok(deleted.into_iter().map(|meta| meta.name).collect())
}

/// The aliases of `a`, `b` and the two backing indices.
fn aliases(indices: &Indices) -> [String; 4] {
    ["a", "b", ".ds-s-000001", ".ds-s-000002"].map(|name| {
        let names: Vec<&str> = indices[name].aliases.keys().map(String::as_str).collect();
        names.join(",")
    })
}

#[rstest]
#[case::add_to_an_index(json!([{"add": {"index": "b", "alias": "new"}}]), ["old", "new", "all", "all,own"])]
#[case::add_to_a_stream(json!([{"add": {"index": "s", "alias": "new"}}]), ["old", "", "all,new", "all,new,own"])]
#[case::one_action_alone(json!({"add": {"index": "b", "alias": "new"}}), ["old", "new", "all", "all,own"])]
#[case::remove_from_an_index(json!([{"remove": {"index": "a", "alias": "old"}}]), ["", "", "all", "all,own"])]
#[case::remove_from_a_stream(json!([{"remove": {"index": "s", "alias": "all"}}]), ["old", "", "", "own"])]
#[case::remove_from_a_matched_stream(json!([{"remove": {"index": "s*", "alias": "all"}}]), ["old", "", "", "own"])]
#[case::remove_what_a_template_gave(json!([{"remove": {"index": "s", "alias": "own"}}]), ["old", "", "all", "all"])]
#[case::remove_by_pattern(json!([{"remove": {"index": "s", "alias": "o*"}}]), ["old", "", "all", "all"])]
#[case::remove_every_alias(json!([{"remove": {"index": "s", "alias": "_all"}}]), ["old", "", "", ""])]
#[case::a_miss_beside_a_change(
    json!([{"remove": {"index": "b", "alias": "x"}}, {"remove": {"index": "a", "alias": "old"}}]),
    ["", "", "all", "all,own"]
)]
#[case::a_miss_after_a_change(
    json!([{"remove": {"index": "a", "alias": "old"}}, {"remove": {"index": "b", "alias": "x"}}]),
    ["", "", "all", "all,own"]
)]
#[case::a_miss_that_may_be(
    json!([{"remove": {"index": "b", "alias": "x", "must_exist": false}}]),
    ["old", "", "all", "all,own"]
)]
fn actions_change_the_aliases(#[case] actions: Value, #[case] expected: [&str; 4]) {
    let mut indices = indices();

    assert_eq!(run(&mut indices, &actions).unwrap(), [""; 0]);

    assert_eq!(aliases(&indices), expected);
}

#[rstest]
#[case::nothing_removed(json!([{"remove": {"index": "b", "alias": "x"}}]), "aliases [x] missing")]
#[case::must_exist(
    json!([{"remove": {"index": "a", "alias": "old"}}, {"remove": {"index": "b", "alias": "x", "must_exist": true}}]),
    "aliases [x] missing"
)]
#[case::missing_index(json!([{"add": {"index": "nope", "alias": "x"}}]), "no such index [nope]")]
#[case::wildcard_without_a_match(json!([{"add": {"index": "nope*", "alias": "x"}}]), "no such index [nope*]")]
#[case::a_stream_is_no_index(json!([{"remove_index": {"index": "s"}}]), "no such index [s]")]
fn actions_that_reach_nothing_are_refused(#[case] actions: Value, #[case] reason: &str) {
    let error = run(&mut indices(), &actions).expect_err("refused");

    assert_eq!(error.reason, reason);
}

#[test]
fn a_blocked_index_keeps_its_aliases() {
    let mut indices = indices();
    let blocked = indices.get_mut("a").expect("a");
    let settings = &json!({"index": {"blocks": {"metadata": true}}});
    blocked.settings = crate::settings::IndexSettings::parse(settings).expect("settings");

    let error = run(
        &mut indices,
        &json!([{"add": {"index": "a", "alias": "x"}}]),
    );

    let reason = error.expect_err("blocked").reason;
    assert!(reason.starts_with("index [a] blocked by"), "{reason}");
}

#[test]
fn remove_index_deletes_and_gives_back_the_index() {
    let mut indices = indices();

    let deleted = run(&mut indices, &json!([{"remove_index": {"index": "a"}}])).unwrap();

    assert_eq!(deleted, ["a"]);
    assert!(!indices.contains_key("a"));
}

#[rstest]
#[case::alias_of_an_index(json!({"remove_index": {"alias": "x"}}), "[alias] is unsupported for [REMOVE_INDEX]")]
#[case::aliases_of_an_index(json!({"remove_index": {"aliases": "x"}}), "[aliases] is unsupported for [REMOVE_INDEX]")]
#[case::must_exist_on_add(json!({"add": {"must_exist": true}}), "[1:21] [add] unknown field [must_exist]")]
#[case::setting_on_remove(json!({"remove": {"routing": "1"}}), "[1:24] [remove] unknown field [routing]")]
#[case::near(json!({"remove": {"indx": "a"}}), "[1:24] [remove] unknown field [indx] did you mean [index]?")]
#[case::near_on_an_index(json!({"remove_index": {"indx": "a"}}), "[1:30] [remove_index] unknown field [indx] did you mean [index]?")]
#[case::unknown(json!({"ad": {}}), "[1:14] [alias_action] unknown field [ad] did you mean [add]?")]
#[case::no_object(json!({"add": []}), "[1:20] [alias_action] add doesn't support values of type: START_ARRAY")]
fn a_part_that_an_action_does_not_have_is_refused(#[case] action: Value, #[case] reason: &str) {
    let body = json!({"actions": [action]}).to_string();

    let error = parse_actions(body.as_bytes()).expect_err("refused");

    let whole = "[aliases] failed to parse field [actions]";
    assert!(error.reason.ends_with(whole), "{}", error.reason);
    assert_eq!(innermost(&error).reason, reason);
}

fn innermost(error: &IndexError) -> &IndexError {
    let cause = error
        .detail
        .as_ref()
        .and_then(|detail| detail.caused_by.as_ref());
    cause.map_or(error, |cause| innermost(cause))
}

#[test]
fn must_exist_is_read_from_remove() {
    let body = json!({"actions": [{"remove": {"index": "a", "alias": "x", "must_exist": true}}]});

    let actions = parse_actions(body.to_string().as_bytes()).unwrap();

    assert!(matches!(
        &actions[..],
        [Action::Remove {
            must_exist: Some(true),
            ..
        }]
    ));
}
