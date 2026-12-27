use rstest::rstest;
use serde_json::json;

use super::*;
use crate::documents::{Documents, meets};

/// Queries `west` with the tag `tag1`, and `err` with `bad` and `tag1`.
fn queries() -> Documents {
    let input = json!({"indices": ["logs"], "queries": [
        {"id": "q1", "name": "west", "query": "region:west", "tags": ["tag1"]},
        {"id": "q2", "name": "e rr", "query": "status:>400", "tags": ["bad", "tag1"]},
    ]});
    Documents::parse(input.as_object().unwrap(), &mut String::new).unwrap()
}

/// What OpenSearch 3.10.1 picked of a document that matches both queries, one that matches `west` and one that matches
/// `err`.
#[rstest]
#[case::name("query[name=west]", [true, true, false])]
#[case::not("!query[name=west]", [false, false, true])]
#[case::not_twice("!!query[name=west]", [true, true, false])]
#[case::or("query[name=west] || query[name=err]", [true, true, true])]
#[case::and_not("query[name=west] && !query[name=err]", [false, true, false])]
#[case::not_either("!(query[name=west] || query[name=err])", [false, false, false])]
#[case::and_before_or("query[name=west] && query[name=err] || query[tag=bad]", [true, false, true])]
#[case::or_after_and("query[tag=bad] || query[name=west] && query[name=err]", [true, false, true])]
#[case::parentheses("(query[tag=bad] || query[name=west]) && query[name=err]", [true, false, true])]
#[case::id("query[id=q1]", [true, true, false])]
#[case::unknown_id("query[id=west]", [false, false, false])]
#[case::a_name_is_no_tag("query[tag=west]", [false, false, false])]
#[case::not_unknown("!query[name=zz]", [true, true, true])]
#[case::spaces("query[name = we st]", [true, true, false])]
#[case::no_spaces("query[name=west]&&query[name=err]", [true, false, false])]
#[case::every("return true", [true, true, true])]
#[case::every_with_semicolon(" return true; ", [true, true, true])]
fn a_condition_picks_documents_by_their_queries(#[case] source: &str, #[case] expected: [bool; 3]) {
    let input = queries();
    let [west, err] = [&input.queries[0], &input.queries[1]];
    let condition = Condition::of_queries(source).unwrap();
    let picked = [&[west, err][..], &[west], &[err]].map(|queries| meets(&condition, queries));
    assert_eq!(picked, expected);
}

/// OpenSearch keeps these, and a run says that it cannot process them, or picks nothing.
#[rstest]
#[case::nothing(" ")]
#[case::a_word("foo")]
#[case::a_constant("true")]
#[case::another_return("returntrue")]
#[case::painless("ctx.results.size() > 0")]
#[case::word_operator("query[name=west] or query[name=err]")]
#[case::no_operator("query[name=west] query[name=err]")]
#[case::nothing_behind_and("query[name=west] &&")]
#[case::nothing_behind_or("query[name=west] ||")]
#[case::nothing_behind_not("!")]
#[case::open_parenthesis("(query[name=west]")]
#[case::closed_parenthesis("query[name=west])")]
#[case::open_bracket("query[name=west")]
#[case::another_part("query[query=q1]")]
fn other_conditions_are_none(#[case] source: &str) {
    assert_eq!(Condition::of_queries(source), None);
}

/// A long condition does not use up the stack; one that is nested deeply is none.
#[test]
fn a_condition_can_be_long_but_not_deep() {
    let long = vec!["query[name=west]"; 100_000].join("||");
    let input = queries();
    assert!(meets(
        &Condition::of_queries(&long).unwrap(),
        &[&input.queries[0]]
    ));
    let nested =
        |depth: usize| format!("{}query[name=west]{}", "(".repeat(depth), ")".repeat(depth));
    assert!(Condition::of_queries(&nested(DEEPEST - 1)).is_some());
    assert_eq!(Condition::of_queries(&nested(DEEPEST)), None);
    assert_eq!(Condition::of_queries(&"!".repeat(100_000)), None);
}

/// What OpenSearch 3.10.1 told when the monitor `a` found something and `b` did not.
#[rstest]
#[case::both("monitor[id=a] && monitor[id=b]", false)]
#[case::one("monitor[id=a]", true)]
#[case::not("!monitor[id=a]", false)]
#[case::unknown("monitor[id=nope]", false)]
#[case::not_unknown("!monitor[id=nope]", true)]
#[case::and_not("monitor[id=a] && !monitor[id=b]", true)]
#[case::either("(monitor[id=a] || monitor[id=nope])", true)]
fn a_condition_over_monitors(#[case] source: &str, #[case] expected: bool) {
    let condition = Condition::of_monitors(source).unwrap();
    assert_eq!(
        condition.holds(&|part, id| part == Part::Id && id == "a"),
        expected
    );
}

#[rstest]
#[case::true_("return true")]
#[case::name("monitor[name=a]")]
#[case::query("query[id=a]")]
#[case::nothing("")]
fn monitors_have_only_ids(#[case] source: &str) {
    assert_eq!(Condition::of_monitors(source), None);
}

#[test]
fn a_condition_knows_what_it_names() {
    let condition = Condition::of_monitors("monitor[id=a] && (!monitor[id=b] || monitor[id=c])");
    let named = ["a", "b", "c", "d"].map(|id| condition.as_ref().unwrap().names(id));
    assert_eq!(named, [true, true, true, false]);
    assert!(!Condition::Any.names("a"));
}
