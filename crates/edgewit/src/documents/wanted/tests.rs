use rstest::rstest;

use super::*;

fn query(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

/// Whether OpenSearch 3.10 shows the source.
#[rstest]
#[case::nothing(&[], true)]
#[case::off(&[("_source", "false")], false)]
#[case::stored(&[("stored_fields", "k")], false)]
#[case::stored_source(&[("stored_fields", "k,_source")], true)]
#[case::both(&[("stored_fields", "k"), ("_source_includes", "k")], true)]
#[case::the_source_wins(&[("stored_fields", "_source"), ("_source", "false")], false)]
#[case::no_names(&[("stored_fields", "")], false)]
fn the_source_is_shown(#[case] given: &[(&str, &str)], #[case] shown: bool) {
    let filter = Shown::parse(&query(given)).unwrap().filter();
    assert_eq!(filter.enabled, shown);
}

#[rstest]
#[case::nothing_said(&[], false)]
#[case::the_source_alone(&[("stored_fields", ""), ("_source", "true")], false)]
#[case::a_field_alone(&[("stored_fields", "k"), ("_source", "false")], false)]
#[case::no_source(&[("_source", "false")], true)]
#[case::no_names(&[("stored_fields", "")], true)]
fn nothing_that_is_kept_may_be_asked(#[case] given: &[(&str, &str)], #[case] empty: bool) {
    assert_eq!(Shown::parse(&query(given)).unwrap().is_empty(), empty);
}

#[test]
fn a_url_names_the_fields_of_the_source() {
    let given = [
        ("_source", "a"),
        ("_source_includes", "b,,c"),
        ("_source_excludes", "c.d"),
    ];
    let filter = url_source(&query(&given)).unwrap();
    assert_eq!(filter.includes, ["b", "c"]);
    assert_eq!(filter.excludes, ["c.d"]);
    assert_eq!(url_source(&query(&given[..1])).unwrap().includes, ["a"]);
}
