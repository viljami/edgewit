use rstest::rstest;

use crate::ppl::{command::Command, parser::parse};

/// The only command of `source=a | {command}`.
fn command(command: &str) -> Command {
    let query = parse(&format!("source=a | {command}")).unwrap_or_else(|error| panic!("{error:?}"));
    query
        .commands
        .into_iter()
        .next()
        .unwrap_or(Command::Reverse)
}

/// `text` as a command of a search in brackets around whose rows are the fields `x` and `y`.
fn around(text: &str) -> Command {
    command(text).around(&|name| ["x", "y"].contains(&name).then(|| name.to_owned()))
}

#[rstest]
#[case::a_condition("where x = a and y > 1", &["x", "y"])]
#[case::a_field("eval b = x + 1", &["x"])]
#[case::the_command_makes_it("eval x = 1", &[])]
#[case::none("where a = 1", &[])]
#[case::no_expression("fields x", &[])]
fn a_command_reads_fields_around_it(#[case] text: &str, #[case] expected: &[&str]) {
    assert_eq!(around(text).read_around(), expected);
}

#[rstest]
#[case::both("where a = 1 and x = b and c = 2", &["where a = 1 and c = 2", "where x = b"])]
#[case::only_own("where a = 1 or b = 2", &["where a = 1 or b = 2"])]
#[case::only_others("where x = b and y = 1", &["where x = b and y = 1"])]
#[case::either("where a = 1 or x = b", &["where a = 1 or x = b"])]
#[case::no_condition("eval b = x", &["eval b = x"])]
fn the_searchs_own_conditions_come_first(#[case] text: &str, #[case] expected: &[&str]) {
    let expected: Vec<Command> = expected.iter().map(|text| around(text)).collect();
    assert_eq!(around(text).own_first(), expected);
}

#[test]
fn equal_searches_are_asked_once() {
    let command = command(
        "where a in [source=b] or c in [source=b] or a in [source=b] and exists [source=b]",
    );
    assert_eq!(command.subsearches().len(), 4);
    let searches = command.asked();
    assert_eq!(searches.len(), 3);
    assert!(command.asks());
    let numbered = command.numbered(&searches);
    assert!(!numbered.asks());
    let Command::Where(condition) = numbered else {
        panic!("a `where` stays one")
    };
    let mut names = Vec::new();
    condition.fields(&mut names);
    assert_eq!(names, ["[0", "[1", "[0", "[2"]);
}
