//! Hidden indices in index expressions (ADR 0110).

use rstest::{fixture, rstest};
use serde_json::json;
use tempfile::TempDir;

use super::{super::Catalog, IndexMeta, States, refuse_stateless};
use crate::catalog::with_hidden;
use crate::{alias::Alias, settings::IndexSettings};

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
