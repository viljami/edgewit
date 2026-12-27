//! Hidden indices in index expressions (ADR 0110).

use rstest::{fixture, rstest};
use serde_json::json;
use tempfile::TempDir;

use super::{super::Catalog, IndexMeta, States, refuse_stateless};
use crate::catalog::with_hidden;
use crate::{
    alias::{Alias, parse_actions},
    settings::IndexSettings,
};

/// `seen`, and the hidden `hid` and `.dot`. The catalog lives in the returned `TempDir`.
#[fixture]
fn catalog() -> (TempDir, Catalog) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    for (name, hidden) in [("seen", false), ("hid", true), (".dot", true)] {
        let settings = IndexSettings::parse(&json!({"index.hidden": hidden})).unwrap();
        catalog
            .create(IndexMeta {
                settings,
                ..IndexMeta::new(name).unwrap()
            })
            .unwrap();
    }
    (dir, catalog)
}

#[rstest]
#[case::every("_all", &["seen"], &[".dot", "hid", "seen"])]
#[case::star("*", &["seen"], &[".dot", "hid", "seen"])]
#[case::prefix("h*", &[], &["hid"])]
#[case::suffix("*d", &[], &["hid"])]
#[case::dot(".*", &[".dot"], &[".dot"])]
#[case::name("hid", &["hid"], &["hid"])]
#[case::list("s*,h*", &["seen"], &["hid", "seen"])]
fn wildcards_reach_hidden_indices_only_when_asked(
    catalog: (TempDir, Catalog),
    #[case] expr: &str,
    #[case] by_default: &[&str],
    #[case] asked: &[&str],
) {
    assert_eq!(catalog.1.resolve(expr).unwrap(), by_default);
    assert_eq!(catalog.1.resolve(&with_hidden(expr)).unwrap(), asked);
}

/// The open `up` and `hid`, and the closed `down`, with the alias `other-*` each; `hid` is hidden.
#[fixture]
fn states() -> (TempDir, Catalog) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    for (name, hidden, closed) in [
        ("up", false, false),
        ("hid", true, false),
        ("down", false, true),
    ] {
        let mut meta = IndexMeta::new(name).unwrap();
        meta.settings = IndexSettings::parse(&json!({"index.hidden": hidden})).unwrap();
        meta.closed = closed;
        meta.aliases
            .insert(format!("other-{name}"), Alias::default());
        catalog.create(meta).unwrap();
    }
    (dir, catalog)
}

#[rstest]
#[case::open("open", &["up"], &["hid", "up"])]
#[case::closed("closed", &["down"], &["down"])]
#[case::both("open,closed", &["down", "up"], &["down", "hid", "up"])]
#[case::hidden("open,hidden", &["hid", "up"], &["hid", "up"])]
#[case::hidden_alone("hidden", &[], &[])]
#[case::none("none", &[], &[])]
fn a_wildcard_reaches_the_states_it_asks_for(
    states: (TempDir, Catalog),
    #[case] asked: &str,
    #[case] every: &[&str],
    #[case] by_alias: &[&str],
) {
    let asked = States::parse(asked).unwrap();

    let resolve = |expr: &str| states.1.resolve(&asked.mark(expr)).unwrap();
    assert_eq!(resolve("_all"), every);
    assert_eq!(resolve("*"), every);
    assert_eq!(resolve("other-*"), by_alias);
}

#[rstest]
#[case::every("*", &["down", "up"])]
#[case::beside_a_name("up,*", &["down", "hid", "up"])]
fn a_hidden_index_is_not_reached_by_an_alias_of_everything(
    states: (TempDir, Catalog),
    #[case] expr: &str,
    #[case] expected: &[&str],
) {
    assert_eq!(states.1.resolve(expr).unwrap(), expected);
}

#[rstest]
#[case::closed_name("down", None)]
#[case::closed_alias("other-down", None)]
#[case::beside_an_open_one("down,up", Some("up"))]
#[case::missing("nope", Some("nope"))]
#[case::wildcard("d*,down", Some("d*"))]
#[case::closed_wildcard("d*****", Some("d***"))]
fn closed_indices_can_be_left_out(
    states: (TempDir, Catalog),
    #[case] expr: &str,
    #[case] expected: Option<&str>,
) {
    assert_eq!(states.1.without_closed(expr).as_deref(), expected);
}

#[rstest]
#[case::none("none", Some("no such index [u*]"))]
#[case::hidden("hidden", Some("no such index [u*]"))]
#[case::open("open", None)]
#[case::closed("closed", None)]
fn a_wildcard_of_no_state_can_be_refused(#[case] states: &str, #[case] refused: Option<&str>) {
    let expr = States::parse(states).unwrap().mark("u*");

    let answer = refuse_stateless(&format!("a,{expr}"));

    assert_eq!(answer.err().map(|error| error.reason).as_deref(), refused);
}

/// The indices `ab`, `ac`, `b` and `ba`; the alias `al` of `ab` and `b`, and `bl` of `ba`.
#[fixture]
fn named() -> (TempDir, Catalog) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    for (name, alias) in [("ab", "al"), ("ac", ""), ("b", "al"), ("ba", "bl")] {
        let mut meta = IndexMeta::new(name).unwrap();
        if !alias.is_empty() {
            meta.aliases.insert(alias.to_owned(), Alias::default());
        }
        catalog.create(meta).unwrap();
    }
    (dir, catalog)
}

#[rstest]
#[case::name("*,-ab", "ac,b,ba")]
#[case::wildcard("*,-a*", "ba")]
#[case::added_again("*,-b*,ba", "ab,ac,ba")]
#[case::everything("*,-*", "")]
#[case::an_alias_leaves_its_indices("*,-al", "ab,ac,b,ba")]
#[case::a_named_alias_stays("bl,a*,-ba", "ab,ac,b,ba")]
#[case::a_named_index_goes("ba,a*,-ba", "ab,ac,b")]
#[case::a_named_alias_goes("bl,ac*,-bl", "ac")]
#[case::nothing_there("*,-none", "no such index [none]")]
#[case::before_a_wildcard("-ab,*", "no such index [-ab]")]
#[case::without_a_wildcard("ab,-ab", "no such index [-ab]")]
#[case::underscore("*,-_x", "no such index [_x]")]
fn an_exclusion_takes_a_name_out(
    named: (TempDir, Catalog),
    #[case] expr: &str,
    #[case] expected: &str,
) {
    let found = named.1.resolve(expr).map(|names| names.join(","));

    assert_eq!(found.unwrap_or_else(|error| error.reason), expected);
}

#[rstest]
#[case::all_there("*,-ab", Some("*,-ab"))]
#[case::names_of_nothing("none,ab,b*,-gone,-ba", Some("ab,b*,-ba"))]
#[case::nothing_left("none,-ab", None)]
fn known_passes_over_names_of_nothing(
    named: (TempDir, Catalog),
    #[case] expr: &str,
    #[case] expected: Option<&str>,
) {
    assert_eq!(named.1.known(expr).as_deref(), expected);
}

/// A wildcard excludes the indices it would reach: a hidden one only when it asks for hidden ones.
#[rstest]
fn an_exclusion_has_the_states_of_the_request(states: (TempDir, Catalog)) {
    let resolve = |asked: &str, expr: &str| {
        let asked = States::parse(asked).unwrap();
        states.1.resolve(&asked.mark(expr)).unwrap()
    };

    assert_eq!(resolve("all", "*,-h*"), ["down", "up"]);
    assert_eq!(resolve("open", "*,hid,-h*"), ["hid", "up"]);
    assert_eq!(resolve("open", "*,hid,-hid"), ["up"]);
}

/// A hidden alias is reached like a hidden index; `.dot` has a hidden alias `.via` and `seen` the hidden `via`.
#[rstest]
#[case::its_name("via", &["seen"], &["seen"])]
#[case::a_wildcard("v*", &[], &["seen"])]
#[case::with_a_dot(".v*", &[".dot"], &[".dot"])]
#[case::excluded("s*,-via", &["seen"], &["seen"])]
fn wildcards_reach_hidden_aliases_only_when_asked(
    catalog: (TempDir, Catalog),
    #[case] expr: &str,
    #[case] by_default: &[&str],
    #[case] asked: &[&str],
) {
    let actions = r#"{"actions": [
        {"add": {"index": "seen", "alias": "via", "is_hidden": true}},
        {"add": {"index": ".dot", "alias": ".via", "is_hidden": true}}
    ]}"#;
    let actions = parse_actions(actions.as_bytes()).unwrap();
    catalog.1.update_aliases(&actions).unwrap();
    assert_eq!(catalog.1.resolve(expr).unwrap(), by_default);
    assert_eq!(catalog.1.resolve(&with_hidden(expr)).unwrap(), asked);
}

/// Its filter holds for an index that a wildcard reaches by it, and not for one that it does not.
#[rstest]
fn a_hidden_alias_filters_what_it_reaches(catalog: (TempDir, Catalog)) {
    let action = r#"{"actions": [{"add": {
        "index": "hid", "alias": "hidden", "is_hidden": true, "filter": {"term": {"n": 1}}
    }}]}"#;
    let action = parse_actions(action.as_bytes()).unwrap();
    catalog.1.update_aliases(&action).unwrap();
    let filtered = |expr: &str| catalog.1.filter_bodies(expr).len();
    assert_eq!(filtered("hidden"), 1);
    assert_eq!(filtered("hidd*"), 0);
    assert_eq!(filtered(&with_hidden("hidd*")), 1);
}
