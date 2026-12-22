//! Hidden indices in index expressions (ADR 0110).

use rstest::{fixture, rstest};
use serde_json::json;
use tempfile::TempDir;

use super::{super::Catalog, IndexMeta, as_sent, asks_for_hidden, with_hidden};
use crate::settings::IndexSettings;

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

#[rstest]
#[case::every("_all", "*")]
#[case::prefix("h*", "h*")]
#[case::name("hid", "hid")]
fn a_message_shows_the_expression_as_sent(#[case] expr: &str, #[case] shown: &str) {
    assert_eq!(as_sent(&with_hidden(expr)), shown);
}

#[rstest]
#[case::all("all", true)]
#[case::both("hidden,open", true)]
#[case::hidden_alone("hidden", false)]
#[case::open("open,closed", false)]
#[case::taken_back("all,none", false)]
#[case::added_again("none,all", true)]
#[case::empty("", false)]
fn the_states_add_up(#[case] states: &str, #[case] hidden: bool) {
    assert_eq!(asks_for_hidden(states).unwrap(), hidden);
}
