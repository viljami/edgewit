use rstest::rstest;

use super::{Found, named};
use crate::ppl::{command::Command, parser::parse};

fn condition(text: &str) -> crate::sql::expression::Expr {
    let query = parse(&format!("source = x | where {text}")).unwrap();
    match query.commands.into_iter().next() {
        Some(Command::Where(condition)) => condition,
        other => panic!("{other:?}"),
    }
}

/// How many bounds, labels and other conditions `text` has.
#[rstest]
#[case::a_label("job = 'a'", (0, 1, 0))]
#[case::not_a_text("job = 5", (0, 0, 1))]
#[case::computed("job = concat('a', 'b')", (0, 1, 0))]
#[case::another_label("job = instance", (0, 0, 1))]
#[case::more_than_a_label("job > 'a'", (0, 0, 1))]
#[case::a_value("@value = 2", (0, 0, 1))]
#[case::a_function("like(job, 'n%')", (0, 0, 1))]
#[case::two_constants("1 = 1", (0, 0, 1))]
#[case::a_time_at_all("isnotnull(@timestamp)", (0, 0, 0))]
#[case::both_ends("@timestamp > '2024-01-01' and @timestamp < '2024-01-02'", (2, 0, 0))]
#[case::a_computed_time("@timestamp > date_sub(timestamp('2024-01-02 00:00:00'), interval 1 day)", (1, 0, 0))]
#[case::all_of_it("@timestamp > '2024-01-01' and job = 'a' and (@value > 2 and instance = 'b')", (1, 2, 1))]
fn a_condition_is_a_bound_a_label_or_left(
    #[case] text: &str,
    #[case] expected: (usize, usize, usize),
) {
    let mut found = Found::default();
    found.add(&condition(text)).unwrap();

    let bounds = usize::from(found.start.is_some()) + usize::from(found.end.is_some());
    assert_eq!((bounds, found.labels.len(), found.left.len()), expected);
}

#[test]
fn a_time_is_read_to_the_second() {
    let mut found = Found::default();
    let text = "@timestamp > '2024-01-01 00:00:00.9' and @timestamp < '2024-01-01 00:00:01'";
    found.add(&condition(text)).unwrap();

    assert_eq!(
        (found.start, found.end),
        (Some(1_704_067_200), Some(1_704_067_201))
    );
}

#[rstest]
#[case::no_time("@timestamp > 'soon'")]
#[case::nothing("@timestamp > null")]
fn what_is_no_time_is_refused(#[case] text: &str) {
    assert!(Found::default().add(&condition(text)).is_err());
}

#[rstest]
#[case("job != 'a'", "!=")]
#[case("job = 'a' or job = 'b'", "or")]
#[case("not job = 'a'", "not")]
#[case("like(job, 'a%')", "like")]
#[case("job in ('a', 'b')", "in")]
#[case("length(job) > 2", ">")]
fn an_operator_has_a_name(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(named(&condition(text)), expected);
}
