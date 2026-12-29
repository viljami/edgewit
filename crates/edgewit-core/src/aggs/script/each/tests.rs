use rstest::rstest;
use serde_json::{Value, json};

use super::MOST;
use crate::aggs::script::{Condition, eval::Failure};

fn ctx() -> Value {
    json!({"results": [
        {
            "opensearch": {"status": "green", "indices": [{"index": "a", "health": "green", "docs": 3}]},
            "west": {
                "status": "red",
                "indices": [
                    {"index": "b", "health": "yellow", "docs": 7},
                    {"index": "c", "health": "red", "docs": 0},
                ],
            },
        },
        {"none": [], "names": ["opensearch", "west"], "two": 2},
    ]})
}

fn holds(source: &str) -> Result<bool, Failure> {
    let read = Condition::parse(source);
    read.unwrap_or_else(|| panic!("not understood: {source}"))
        .holds(&ctx())
}

#[rstest]
#[case::an_entry(
    "for (row in ctx.results[0].west.indices) { if (row.health == 'red') { return true } } return false",
    true
)]
#[case::no_entry(
    "for (row in ctx.results[0].opensearch.indices) { if (row.health == 'red') { return true } } return false",
    false
)]
#[case::nothing_after_it(
    "for (row in ctx.results[0].opensearch.indices) { if (row.health == 'red') return true; }",
    false
)]
#[case::the_first_that_returns(
    "for (row in ctx.results[0].west.indices) { if (row.docs > 1) return true; if (row.docs == 0) return false; } \
     return false",
    true
)]
#[case::with_a_type(
    "for (def row : ctx.results[0].west.indices) { if (row.docs == 7) { return true; } } return false;",
    true
)]
#[case::texts(
    "for (String name : ctx.results[1].names) { if (name == 'west') { return true } } return false",
    true
)]
#[case::empty(
    "for (row in ctx.results[1].none) { if (true) { return false } } return true",
    true
)]
#[case::names_of_an_object(
    "for (cluster in ctx.results[0].keySet()) { if (ctx.results[0][cluster].status == 'red') return true }",
    true
)]
#[case::get_by_a_name(
    "for (cluster in ctx.results[0].keySet()) { if (ctx.results[0].get(cluster).status == 'blue') return true }",
    false
)]
#[case::values_of_an_object(
    "for (cluster in ctx.results[0].values()) { if (cluster.status == 'red') return true } return false",
    true
)]
#[case::in_each_other(
    "for (cluster in ctx.results[0].keySet()) { for (row in ctx.results[0][cluster].indices) { \
     if (cluster == 'west' && row.index == 'c') { return true } } } return false",
    true
)]
#[case::outer_entry_in_the_inner(
    "for (cluster in ctx.results[0].values()) { for (row in cluster.indices) { \
     if (cluster.status == 'red' && row.health == 'yellow') { return true } } } return false",
    true
)]
#[case::after_each_other(
    "for (a in ctx.results[1].none) { if (true) return true; } for (b in ctx.results[1].names) { if (b == 'west') return true; } \
     return false",
    true
)]
#[case::a_variable_inside(
    "for (row in ctx.results[0].west.indices) { def docs = row.docs + 1; if (docs == 8) { return true } } return false",
    true
)]
#[case::a_variable_before(
    "def rows = ctx.results[0].west.indices; for (row in rows) { if (row.docs == 7) { return true } } return false",
    true
)]
#[case::a_text_as_the_name(
    "def cluster = 'west'; return ctx.results[0][cluster].status == 'red'",
    true
)]
#[case::names_are_counted("ctx.results[0].keySet().size() == 2", true)]
#[case::names_are_looked_for("ctx.results[0].keySet().contains('west')", true)]
fn a_loop_returns_what_its_first_match_gives(#[case] source: &str, #[case] expected: bool) {
    assert_eq!(holds(source), Ok(expected), "{source}");
}

#[rstest]
#[case::nothing_there(
    "for (row in ctx.results[0].east) { if (true) return true; }",
    Failure::Null
)]
#[case::a_number(
    "for (row in ctx.results[1].two) { if (true) return true; }",
    Failure::Type
)]
#[case::an_object(
    "for (row in ctx.results[0]) { if (true) return true; }",
    Failure::Type
)]
#[case::a_number_as_the_name(
    "for (row in ctx.results[0].west.indices) { if (ctx.results[0][row.docs] != null) return true; }",
    Failure::Type
)]
fn a_loop_needs_a_list(#[case] source: &str, #[case] expected: Failure) {
    let source = source.replace("[row.docs]", ".get(docs)");
    let source = source.replace("{ if (ctx", "{ def docs = row.docs; if (ctx");
    assert_eq!(holds(&source), Err(expected), "{source}");
}

#[rstest]
#[case::always_returns(
    "for (row in ctx.results) { if (row == null) { return true } else { return false } }"
)]
#[case::no_list("for (row in 3) { if (row == 1) return true; }")]
#[case::no_name("for (in ctx.results) { if (true) return true; }")]
#[case::the_root("for (ctx in ctx.results) { if (true) return true; }")]
#[case::no_block("for (row in ctx.results) if (row == null) return true;")]
#[case::open("for (row in ctx.results) { if (row == null) return true;")]
#[case::counted("for (int i = 0; i < 3; i++) { if (true) return true; }")]
#[case::entry_outside("for (row in ctx.results) { if (true) return true; } return row == null")]
#[case::values_elsewhere("ctx.results[0].values().size() == 2 && ctx.results[0].values()[0] == 1")]
#[case::unknown_name("return ctx.results[0][cluster] == 1")]
fn other_loops_are_not_understood(#[case] source: &str) {
    assert_eq!(Condition::parse(source), None, "{source}");
}

#[test]
fn a_run_looks_at_so_many_entries() {
    let source = "for (a in ctx.results) { for (b in ctx.results) { if (b == 1) { return true } } } return false";
    let condition = Condition::parse(source).unwrap();
    let of = |size: usize| condition.holds(&json!({"results": vec![0; size]}));

    assert_eq!(of(300), Ok(false));
    assert_eq!(of(317), Err(Failure::Endless));

    let one = Condition::parse("for (a in ctx.results) { if (a == 1) { return true } }").unwrap();
    assert_eq!(one.holds(&json!({"results": vec![0; MOST]})), Ok(false));
    assert_eq!(
        one.holds(&json!({"results": vec![0; MOST + 1]})),
        Err(Failure::Endless)
    );
}
