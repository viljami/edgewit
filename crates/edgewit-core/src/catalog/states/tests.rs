use rstest::rstest;

use super::{States, as_sent, with_hidden};

fn states(open: bool, closed: bool, hidden: bool) -> States {
    States {
        open,
        closed,
        hidden,
    }
}

#[rstest]
#[case::all("all", states(true, true, true))]
#[case::two("hidden,open", states(true, false, true))]
#[case::closed("closed", States::CLOSED)]
#[case::taken_back("all,none", states(false, false, false))]
#[case::added_again("none,open", States::OPEN)]
#[case::empty("", states(false, false, false))]
fn each_state_adds_to_the_ones_before(#[case] given: &str, #[case] expected: States) {
    assert_eq!(States::parse(given).unwrap(), expected);
}

#[test]
fn a_wildcard_keeps_every_combination_of_states() {
    for bits in 0..8 {
        let states = States::from_bits(bits);
        for expr in ["_all", "a*b*", "x,**"] {
            assert_eq!(States::of(&states.mark(expr)), Some(states), "{expr}");
        }
    }
}

#[rstest]
#[case::star("a*")]
#[case::hidden_too("a**")]
#[case::name("a")]
fn nothing_else_names_states(#[case] expr: &str) {
    assert_eq!(States::of(expr), None);
}

#[test]
fn hidden_indices_are_added_only_where_no_states_are_named() {
    assert_eq!(with_hidden("a*,b*"), "a**,b**");
    let marked = States::OPEN.mark("a*");
    assert_eq!(with_hidden(&marked), marked);
}

#[rstest]
#[case::prefix("h*")]
#[case::two("*h*x")]
#[case::name("hid")]
fn a_message_shows_the_expression_as_sent(#[case] expr: &str) {
    assert_eq!(as_sent(&with_hidden(expr)), expr);
    assert_eq!(as_sent(&States::OPEN.mark(expr)), expr);
}
