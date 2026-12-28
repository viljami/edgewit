use rstest::rstest;
use serde_json::{Value, json};

use super::Meeting;
use crate::{
    mapping::Mappings,
    ppl::{command::Command, parser::parse, table::Table},
};

fn table(rows: &[Value]) -> Table {
    let mappings = json!({"properties": {"k": {"type": "keyword"}, "n": {"type": "long"}}});
    Table::of_sources(&Mappings::parse(&mappings).unwrap_or_default(), rows)
}

/// The places on the right that each row on the left meets, `None` for one that has no value to match by.
fn met(condition: Option<&str>, is_any: bool) -> Vec<Option<Vec<usize>>> {
    let left = table(&[
        json!({"k": "a", "n": 1}),
        json!({"n": 2}),
        json!({"k": "b", "n": 3}),
    ]);
    let right = table(&[
        json!({"k": "b", "n": 3}),
        json!({"k": "a", "n": 9}),
        json!({"n": 1}),
        json!({"k": "a", "n": 0}),
    ]);
    let commands = condition.map(|text| {
        parse(&format!("source=x | where {text}"))
            .unwrap_or_else(|error| panic!("{error:?}"))
            .commands
    });
    let condition = commands.iter().flatten().find_map(|command| match command {
        Command::Where(condition) => Some(condition),
        _ => None,
    });
    let mut meeting =
        Meeting::new(condition, &left, &right).unwrap_or_else(|error| panic!("{error:?}"));
    if is_any {
        meeting = meeting.any();
    }
    let mut found = Vec::new();
    let done = meeting.each(left.rows, &right.rows, |_, met| {
        found.push(met.map(<[usize]>::to_vec));
        Ok(())
    });
    assert_eq!(done, Ok(()));
    found
}

#[rstest]
#[case::no_condition(None, [Some(vec![0, 1, 2, 3]), Some(vec![0, 1, 2, 3]), Some(vec![0, 1, 2, 3])])]
#[case::equal(Some("`<k` = `>k`"), [Some(vec![1, 3]), None, Some(vec![0])])]
#[case::sides_swapped(Some("`>k` = `<k`"), [Some(vec![1, 3]), None, Some(vec![0])])]
#[case::two_keys(Some("`<k` = `>k` and `<n` = `>n`"), [Some(vec![]), None, Some(vec![0])])]
#[case::a_key_and_the_rest(Some("`<k` = `>k` and `<n` < `>n`"), [Some(vec![1]), None, Some(vec![])])]
#[case::computed_keys(Some("`<n` + 8 = `>n`"), [Some(vec![1]), Some(vec![]), Some(vec![])])]
#[case::only_the_rest(Some("`<n` > `>n`"), [Some(vec![3]), Some(vec![2, 3]), Some(vec![2, 3])])]
#[case::one_side_alone(Some("`<n` = 1"), [Some(vec![0, 1, 2, 3]), Some(vec![]), Some(vec![])])]
#[case::both_of_one_side(Some("`>n` = `>n` + 0 and `<k` = `>k`"), [Some(vec![1, 3]), None, Some(vec![0])])]
fn rows_meet_by_their_values(
    #[case] condition: Option<&str>,
    #[case] expected: [Option<Vec<usize>>; 3],
) {
    assert_eq!(met(condition, false), expected);
}

#[test]
fn a_row_stops_at_the_first_that_it_meets() {
    let found = met(Some("`<n` > `>n`"), true);
    assert_eq!(found, [Some(vec![3]), Some(vec![2]), Some(vec![2])]);
}
