use rstest::rstest;

use crate::ppl::parser::parse;

/// The commands of `query`, by whether they ask a search in brackets.
fn asking(query: &str) -> Vec<bool> {
    let query = parse(query).unwrap_or_else(|error| panic!("{query}: {error:?}"));
    query
        .commands
        .iter()
        .map(crate::ppl::command::Command::asks)
        .collect()
}

#[rstest]
#[case::plain("where k in [source=b | fields k]", &[true])]
#[case::with_its_command("where k in [SEARCH Source = b | fields k] | head", &[true, false])]
#[case::none("where a = 1 and k in (1, 2)", &[false])]
#[case::names("where multi_match([source, b], 'x')", &[false])]
#[case::after_names("where multi_match([a, b], 'x') and exists [source=b]", &[true])]
#[case::two("where exists [source=b] and not exists [source=c]", &[true])]
#[case::in_another("where exists [source=b | where exists [source=c]] | reverse", &[true, false])]
#[case::a_field_for_each("eval a = 1, b = [source=b | stats count()], c = b", &[false, true, false])]
#[case::fields_together("eval a = 1, b = 2", &[false])]
#[case::counted("stats count(eval(exists [source=b])) as n by k", &[true])]
#[case::in_the_next("head 1 | where k in [source=b]", &[false, true])]
fn searches_in_brackets_are_read(#[case] commands: &str, #[case] expected: &[bool]) {
    assert_eq!(asking(&format!("source=a | {commands}")), expected);
}

#[rstest]
#[case::no_source("where k in [fields k]", "[in]")]
#[case::empty("where k in []", "[in]")]
#[case::left_open("where k in [source=b | fields k", "[<EOF>]")]
#[case::in_a_sort("sort [source=b]", "[[]")]
#[case::no_operator("where k [source=b]", "[[]")]
#[case::values_without_a_search("where (a, b) = 1", "[,]")]
#[case::values_and_more("where (a, b c) in [source=b]", "[c]")]
fn what_does_not_parse_is_named(#[case] commands: &str, #[case] at: &str) {
    let error = parse(&format!("source=a | {commands}")).err();
    let details = error.map(|error| error.details).unwrap_or_default();
    let start = format!("{at} is not a valid term at this part of the query: ");
    assert!(details.starts_with(&start), "{details}");
}

#[test]
fn a_query_reads_the_indices_in_its_conditions() {
    let query = "source=a | where k in [source=b | where exists [source=c]] | eval x = [source=d | append [source=e]] | appendpipe [where exists [source=f]]";
    let query = parse(query).unwrap_or_else(|error| panic!("{error:?}"));
    let mut found = query.indices();
    found.sort_unstable();
    assert_eq!(found, ["a", "b", "c", "d", "e", "f"]);
}

#[test]
fn a_command_ends_at_its_bracket() {
    let query = "| multisearch [source=a | where multi_match([k, t], 'x')] [source=b | fields k]";
    assert_eq!(asking(query), [false]);
}
