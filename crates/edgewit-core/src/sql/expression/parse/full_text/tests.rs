use rstest::rstest;

use crate::{ppl, sql::parser::parse};

/// What does not read is told by the token it stops at.
#[rstest]
#[case::no_words("match(t)", ")")]
#[case::no_field("match(, 'a')", ",")]
#[case::second_text("match(t, 'a', 'b')", "'b'")]
#[case::unknown_option("match(t, 'a', nope='x')", "nope")]
#[case::option_without_value("match(t, 'a', slop)", ")")]
#[case::bare_value("match(t, 'a', operator=and)", "and")]
#[case::computed_words("match(t, upper('a'))", "upper")]
#[case::list_left_open("multi_match([t, 'a')", ")")]
#[case::weight_missing("multi_match([t^], 'a')", "]")]
#[case::no_list("query_string('a')", "'a'")]
#[case::named_without_words("multi_match(fields='t')", ")")]
#[case::named_twice("multi_match(query='a', query='b')", "query")]
#[case::named_fields_twice("multi_match(query='a', fields='t', fields='u')", "fields")]
#[case::named_unknown("multi_match(query='a', nope='b')", "nope")]
#[case::score_of_a_condition("score(n > 2, 3)", "n")]
#[case::score_of_a_score("score(score(match(t, 'a')), 3)", "score")]
#[case::score_of_another("score(upper(t), 3)", "upper")]
#[case::weight_text("score(match(t, 'a'), 'x')", "'x'")]
#[case::weight_below_zero("score(match(t, 'a'), -1)", "-1")]
#[case::not_equal("t != match_query('a')", ")")]
#[case::two_after_a_field("t = match_query('a', 'b')", ",")]
#[case::highlight_option("highlight(t, slop=1) = 1", "slop")]
fn a_call_stops_at_what_it_does_not_take(#[case] condition: &str, #[case] token: &str) {
    let error = parse(&format!("SELECT * FROM a WHERE {condition}")).map_err(|error| error.details);

    let Err(details) = error else {
        panic!("it reads");
    };
    assert!(
        details.starts_with(&format!("ERROR. token : {token}, pos : ")),
        "{details}"
    );
}

/// PPL takes a list or none, and none of the functions that only SQL has.
#[rstest]
#[case::list("multi_match(['t', u^2], 'a')", true)]
#[case::no_list("query_string('a', default_operator='and')", true)]
#[case::one("match('t', 'a')", true)]
#[case::phrase("match_phrase(t, 'a')", true)]
#[case::query("query('a')", false)]
#[case::wildcard("wildcard_query(t, 'a')", false)]
#[case::score("score(match(t, 'a'))", false)]
#[case::highlight("highlight(t)", false)]
#[case::after_a_field("t = match_phrase('a')", false)]
#[case::named("multi_match(query='a', fields='t')", false)]
fn ppl_reads_its_own(#[case] condition: &str, #[case] reads: bool) {
    let query = ppl::parser::parse(&format!("source=a | where {condition}"));

    assert_eq!(query.is_ok(), reads, "{query:?}");
}
