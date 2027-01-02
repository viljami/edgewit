use rstest::rstest;

use super::*;

#[rstest]
#[case::named("boss", "ann", true)]
#[case::by_a_pattern("boss", "team-1", true)]
#[case::not_named("boss", "bob", false)]
#[case::not_even_itself("boss", "boss", false)]
#[case::another("ann", "boss", false)]
#[case::in_capitals("Boss", "ann", false)]
fn a_user_may_act_as_those_of_its_list(
    #[case] name: &str,
    #[case] other: &str,
    #[case] expected: bool,
) {
    let list = vec!["ann".to_owned(), "team-*".to_owned()];

    let rules = Rules::new(&BTreeMap::from([("boss".to_owned(), list)]));

    assert_eq!(rules.allow(name, other), expected);
}
