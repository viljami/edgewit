use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::json;

use super::{
    Action, Alias, check, filters, parse_actions, single_index, validate_name, write_index,
};
use crate::{catalog::IndexMeta, error::ErrorKind, search::query::Query};

fn alias(filter: Option<serde_json::Value>, is_write_index: Option<bool>) -> Alias {
    Alias {
        filter,
        is_write_index,
        ..Alias::default()
    }
}

/// Indices `a` and `b`: both in `both`, only `a` in `solo`, `a` the write index of `w`, `a` filtered in `f`.
fn indices() -> BTreeMap<String, IndexMeta> {
    let mut a = IndexMeta::new("a").unwrap();
    a.aliases = BTreeMap::from([
        ("both".to_owned(), Alias::default()),
        ("solo".to_owned(), Alias::default()),
        ("w".to_owned(), alias(None, Some(true))),
        ("f".to_owned(), alias(Some(json!({"term": {"x": 1}})), None)),
    ]);
    let mut b = IndexMeta::new("b").unwrap();
    b.aliases = BTreeMap::from([
        ("both".to_owned(), Alias::default()),
        ("w".to_owned(), Alias::default()),
        ("f".to_owned(), Alias::default()),
    ]);
    BTreeMap::from([("a".to_owned(), a), ("b".to_owned(), b)])
}

#[rstest]
#[case::index("b", "b")]
#[case::only_index("solo", "a")]
#[case::write_index("w", "a")]
fn writes_go_to_the_write_index(#[case] name: &str, #[case] expected: &str) {
    assert_eq!(write_index(&indices(), name).unwrap(), expected);
}

#[test]
fn writes_need_a_write_index() {
    let err = write_index(&indices(), "both").unwrap_err();
    assert_eq!(err.kind, ErrorKind::IllegalArgumentException);
    assert!(
        err.reason
            .starts_with("no write index is defined for alias [both].")
    );
    let missing = write_index(&indices(), "nope").unwrap_err();
    assert_eq!(missing.kind, ErrorKind::IndexNotFoundException);
}

#[test]
fn reads_need_one_index() {
    assert_eq!(single_index(&indices(), "solo").unwrap(), "a");
    let err = single_index(&indices(), "w").unwrap_err();
    assert_eq!(
        err.reason,
        "alias [w] has more than one index associated with it [a, b], can't execute a single index op"
    );
}

#[test]
fn filters_apply_only_through_filtered_aliases() {
    let through_alias = filters(&indices(), "f");
    assert_eq!(through_alias.keys().collect::<Vec<_>>(), ["a"]);
    assert!(matches!(through_alias["a"], Query::Term { .. }));
    assert!(filters(&indices(), "f,a").is_empty());
    assert!(filters(&indices(), "f,both").is_empty());
}

#[rstest]
#[case::underscore("_a", "Invalid alias name [_a]: must not start with '_', '-', or '+'")]
#[case::comma("a,b", r#"Invalid alias name [a,b]: must not contain the following characters [ , ", *, \, <, |, ,, >, /, ?]"#)]
#[case::dot("..", "Invalid alias name [..]: must not be '.' or '..'")]
fn alias_names_follow_opensearch(#[case] name: &str, #[case] reason: &str) {
    let err = validate_name(name).unwrap_err();
    assert_eq!(err.kind, ErrorKind::InvalidAliasNameException);
    assert_eq!(err.reason, reason);
}

#[test]
fn upper_case_alias_names_are_allowed() {
    assert!(validate_name("Upper").is_ok());
}

#[test]
fn actions_parse_lists_and_single_names() {
    let actions = parse_actions(
        br#"{"actions":[{"add":{"indices":["a","b"],"alias":"x","is_write_index":true}},{"remove":{"index":"a","aliases":["y"],"must_exist":false}},{"remove_index":{"index":"c"}}]}"#,
    )
    .unwrap();
    assert_eq!(
        actions,
        [
            Action::Add {
                indices: vec!["a".into(), "b".into()],
                aliases: vec!["x".into()],
                alias: alias(None, Some(true)),
            },
            Action::Remove {
                indices: vec!["a".into()],
                aliases: vec!["y".into()],
                must_exist: Some(false),
            },
            Action::RemoveIndex {
                indices: vec!["c".into()],
            },
        ]
    );
}

#[rstest]
#[case::empty("", ErrorKind::ParseException, "request body is required")]
#[case::no_actions(
    r#"{"actions":[]}"#,
    ErrorKind::IllegalArgumentException,
    "No action specified"
)]
#[case::no_actions(
    r#"{"action":[]}"#,
    ErrorKind::XContentParseException,
    "[1:2] [aliases] unknown field [action] did you mean [actions]?"
)]
#[case::unknown_action(
    r#"{"actions":[{"bogus":{}}]}"#,
    ErrorKind::XContentParseException,
    "[1:22] [aliases] failed to parse field [actions]"
)]
fn actions_refuse_bad_bodies(#[case] body: &str, #[case] kind: ErrorKind, #[case] reason: &str) {
    let err = parse_actions(body.as_bytes()).unwrap_err();
    assert_eq!((err.kind, err.reason.as_str()), (kind, reason));
}

/// An alias is hidden on all its indices or on none (ADR 0366).
#[test]
fn an_alias_is_hidden_everywhere_or_nowhere() {
    let mut indices = indices();
    let mut hide = |index: &str| {
        let meta = indices.get_mut(index).unwrap();
        meta.aliases.get_mut("both").unwrap().is_hidden = Some(true);
        check(&indices)
    };
    let refused = hide("b").unwrap_err();
    assert_eq!(refused.kind, ErrorKind::IllegalStateException);
    assert_eq!(
        refused.reason,
        "alias [both] has is_hidden set to true on indices [b] but does not have is_hidden set to true on indices [a]; \
         alias must have the same is_hidden setting on all indices"
    );
    hide("a").unwrap();
}
