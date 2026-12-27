use std::collections::BTreeSet;

use rstest::rstest;

use super::{asks_for, missing};

/// OpenSearch 3.10.1's answers for the aliases `new`, `news` and `old`, by `GET /_alias/{names}`.
#[rstest]
#[case::name("new", &["new"], &[])]
#[case::all("_all", &["new", "news", "old"], &[])]
#[case::excluded("n*,-new", &["news"], &[])]
#[case::excluded_by_a_wildcard("*,-n*", &["old"], &[])]
#[case::added_again("*,-n*,new", &["new", "old"], &[])]
#[case::excluded_name_of_nothing("n*,-none", &["new", "news"], &[])]
#[case::exclusion_alone("-new", &[], &["-new"])]
#[case::exclusion_without_a_wildcard("new,-new", &[], &["-new", "new"])]
#[case::name_that_a_wildcard_excludes("new,-n*", &[], &[])]
#[case::name_that_a_later_part_excludes("none,n*,-none", &["new", "news"], &[])]
#[case::missing("none,new", &["new"], &["none"])]
#[case::everything("*,-*", &[], &[])]
fn names_ask_for_aliases(#[case] names: &str, #[case] expected: &[&str], #[case] missed: &[&str]) {
    let found: BTreeSet<&str> = ["new", "news", "old"]
        .into_iter()
        .filter(|alias| asks_for(names.split(','), alias))
        .collect();

    assert_eq!(found.iter().copied().collect::<Vec<_>>(), expected);
    let missing = missing(names, &found);
    assert_eq!(missing.iter().collect::<Vec<_>>(), missed);
}
