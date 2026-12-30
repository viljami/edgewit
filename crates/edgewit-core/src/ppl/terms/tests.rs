use rstest::rstest;
use serde_json::json;

use super::condition;
use crate::{
    mapping::Mappings,
    ppl::{parser::parse, plan::unqualified},
    sql::expression::Expr,
};

fn mappings() -> Mappings {
    let mappings = json!({"properties": {
        "k": {"type": "keyword"}, "one": {"type": "constant_keyword", "value": "x"}, "t": {"type": "text"},
        "m": {"type": "match_only_text"}, "n": {"type": "long"}, "a b": {"type": "keyword"},
    }});
    Mappings::parse(&mappings).expect("mappings")
}

/// The query string that the search for `terms` is.
fn written(terms: &str) -> String {
    let query = parse(&format!("source=i as s {terms}")).expect("a query");
    match unqualified(query, &mappings()).filter {
        Some(Expr::FullText(call)) => {
            assert!(call.fields.is_empty() && call.options.is_empty());
            call.query.clone()
        }
        other => panic!("{other:?}"),
    }
}

#[rstest]
#[case::word("error", "error")]
#[case::special("payment-service", r"payment\-service")]
#[case::phrase("'payment service'", "\"payment service\"")]
#[case::one_word("'error'", "error")]
#[case::phrase_with_signs(r#""a: (b)""#, r#""a\: \(b\)""#)]
#[case::pattern("pay*", "pay*")]
#[case::whole_number("200", "200")]
#[case::fraction("1.50", "1.50")]
#[case::exponent("1e3", "1000.0")]
#[case::plus("+200", "200")]
#[case::minus("-5", "-5")]
#[case::address("10.0.0.1", "10.0.0.1")]
#[case::flag("TRUE", "true")]
#[case::nothing("''", "\"\"")]
#[case::quoted_and("'AND'", "\"AND\"")]
#[case::quoted_or("'OR'", "\"OR\"")]
#[case::quoted_not("'NOT'", "\"NOT\"")]
fn words_are_looked_for_anywhere(#[case] terms: &str, #[case] expected: &str) {
    assert_eq!(written(terms), expected);
}

#[rstest]
#[case::equal("n=1", "n:1")]
#[case::not_equal("n != 1", "( _exists_:n AND NOT n:1 )")]
#[case::less("n<1", "n:<1")]
#[case::at_most("n<=1", "n:<=1")]
#[case::greater("n>1", "n:>1")]
#[case::at_least("n>=1", "n:>=1")]
#[case::below_zero("n>-1", r"n:>\-1")]
#[case::one_of("n in (1, -2)", r"n:( 1 OR \-2 )")]
#[case::spaces("`a b`=x", r"a\ b:x")]
#[case::qualified("s.n=1 or i.n in (2)", "(n:1 OR n:( 2 ))")]
#[case::unknown("nope='a b*'", "nope:\"a b*\"")]
#[case::keyword("k='a b'", "k:\"a b\"")]
#[case::keyword_word("k='a'", "k:a")]
#[case::keyword_pattern("k='a b*'", r"k:a\ b*")]
#[case::one_character("k='a b?'", r"k:a\ b?")]
#[case::escaped_wildcard(r"k='a b\*'", "k:\"a b\\*\"")]
#[case::constant("one='a b*'", r"one:a\ b*")]
#[case::text("t='a'", "t:\"a\"")]
#[case::text_unquoted("t=a", "t:a")]
#[case::text_pattern("t='a*'", "t:a*")]
#[case::text_phrase("t='a b*'", "t:\"a b*\"")]
#[case::match_only("m='a'", "m:\"a\"")]
#[case::in_texts("t in ('a', b)", "t:( \"a\" OR b )")]
fn fields_are_compared(#[case] terms: &str, #[case] expected: &str) {
    assert_eq!(written(terms), expected);
}

#[rstest]
#[case::beside("a b c", "(a) AND (b) AND (c)")]
#[case::and("a and b", "(a AND b)")]
#[case::or("a or b", "(a OR b)")]
#[case::or_before_and("a and b or c", "(a AND (b OR c))")]
#[case::or_first("a or b and c or d", "((a OR b) AND (c OR d))")]
#[case::in_turn("a and b and c", "((a AND b) AND c)")]
#[case::not("not a", "NOT(a)")]
#[case::not_before_or("not a or b", "(NOT(a) OR b)")]
#[case::not_not("not not a", "NOT(NOT(a))")]
#[case::not_group("not (a or b)", "NOT(((a OR b)))")]
#[case::group("(a) b", "((a)) AND (b)")]
fn terms_are_joined(#[case] terms: &str, #[case] expected: &str) {
    assert_eq!(written(terms), expected);
}

#[test]
fn without_terms_there_is_no_condition() {
    assert_eq!(condition(&[], &mappings()), None);
}
