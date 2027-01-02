use rstest::rstest;

use super::*;

#[rstest]
#[case::all(&["a", "b"], &["a"], true)]
#[case::more_than_needed(&["a", "b", "c"], &["a"], true)]
#[case::not_that_of_a_node(&["a"], &["a"], false)]
#[case::not_a_forced_one(&["b"], &["a"], false)]
fn every_value_needs_a_weight(
    #[case] weighted: &[&str],
    #[case] forced: &[&str],
    #[case] fits: bool,
) {
    let weights = weighted.iter().map(|value| ((*value).to_owned(), 1.0));
    let forced: Vec<String> = forced.iter().map(|value| (*value).to_owned()).collect();
    let node = |name: &str, value: &str| BTreeMap::from([(name.to_owned(), value.to_owned())]);
    let nodes = [node("zone", "b"), node("rack", "r")];
    let found = complete(&weights.collect(), &forced, &nodes, "zone");
    assert_eq!(found.is_ok(), fits);
}
