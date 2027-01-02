use rstest::rstest;

use super::*;

#[rstest]
#[case::a_document("indices:data/write/index", true)]
#[case::a_bulk("indices:data/write/bulk[s]", true)]
#[case::deleting("indices:admin/delete", true)]
#[case::a_mapping("indices:admin/mapping/put", true)]
#[case::settings("indices:admin/settings/update", true)]
#[case::closing("indices:admin/close", true)]
#[case::aliases("indices:admin/aliases", true)]
#[case::restoring("cluster:admin/snapshot/restore", true)]
#[case::listing_aliases("indices:admin/aliases/get", false)]
#[case::creating("indices:admin/create", false)]
#[case::opening("indices:admin/open", false)]
#[case::refreshing("indices:admin/refresh", false)]
#[case::searching("indices:data/read/search", false)]
#[case::reading_settings("indices:monitor/settings/get", false)]
fn only_changes_are_kept_from_others(#[case] action: &str, #[case] expected: bool) {
    assert_eq!(changes(action), expected);
}

#[rstest]
#[case::none(&[], true)]
#[case::another(&["ops"], true)]
#[case::one_of_them(&["ops", "team_a"], false)]
fn a_role_that_fits_opens_every_index(#[case] roles: &[&str], #[case] is_closed: bool) {
    let protection = Protection::new(&["a*".to_owned(), "b".to_owned()], &["team_*".to_owned()]);
    let roles = roles.iter().map(|&role| role.to_owned()).collect();

    let closed = protection.against(&roles);

    assert_eq!(closed.matches("abc"), is_closed);
    assert_eq!(closed.matches("b"), is_closed);
    assert!(!closed.matches("c"));
}
