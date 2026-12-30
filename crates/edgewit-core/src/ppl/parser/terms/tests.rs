use rstest::rstest;

use crate::ppl::{
    parser::{invalid, parse},
    syntax,
    terms::{Comparison, Term, Value},
};

fn word(text: &str) -> Term {
    Term::Anywhere(Value {
        text: text.to_owned(),
        is_quoted: false,
        is_number: false,
    })
}

fn time(comparison: Comparison, text: &str) -> Term {
    let value = Value {
        text: text.to_owned(),
        is_quoted: false,
        is_number: false,
    };
    Term::Field("@timestamp".to_owned(), comparison, value)
}

#[rstest]
#[case::after("source=i a b", &["a", "b"])]
#[case::before("a b source=i", &["a", "b"])]
#[case::both("search a source=i b", &["a", "b"])]
#[case::words_of_ppl("search where index=i source index stats", &["where", "source", "index", "stats"])]
#[case::none("search index = i", &[])]
#[case::up_to_a_command("source=i a | head 1", &["a"])]
fn terms_stand_beside_the_source(#[case] query: &str, #[case] words: &[&str]) {
    let query = parse(query).expect("a query");
    let words: Vec<Term> = words.iter().map(|text| word(text)).collect();
    assert_eq!((query.index.as_str(), query.terms), ("i", words));
}

#[rstest]
#[case::last("source=a x source=i", "i", 2)]
#[case::three("source=a index=b source=i source='c'", "i", 3)]
#[case::text("source=i source='a'", "i", 1)]
#[case::number("source=i source=5", "i", 1)]
#[case::in_brackets("source=i (source=a)", "i", 1)]
#[case::after_not("source=i not source=a", "i", 1)]
#[case::after_or("source=a or source=b source=i", "i", 1)]
#[case::several("source=a, i x=1", "a,i", 1)]
#[case::in_another_search("source=i | append [source=a]", "i", 0)]
#[case::after_a_list("source=a k in (b, c) source=i", "i", 2)]
fn the_last_source_is_searched(#[case] query: &str, #[case] index: &str, #[case] terms: usize) {
    let query = parse(query).expect("a query");
    assert_eq!((query.index.as_str(), query.terms.len()), (index, terms));
}

#[rstest]
#[case::number("earliest=1700000000", &[time(Comparison::AtLeast, "1700000000000")])]
#[case::several_signs("latest=-1d@d", &[time(Comparison::AtMost, "now-1d/d")])]
#[case::called("LATEST=now() a", &[time(Comparison::AtMost, "now"), word("a")])]
#[case::in_group("(earliest=+1h)", &[Term::Group(Box::new(time(Comparison::AtLeast, "now+1h")))])]
#[case::called_in_group("(latest=now())", &[Term::Group(Box::new(time(Comparison::AtMost, "now")))])]
#[case::quoted("earliest='2024-01-02 10:00:00' a", &[time(Comparison::AtLeast, "2024-01-02T10:00:00"), word("a")])]
#[case::up_to_a_pipe("latest=@d| head 1", &[time(Comparison::AtMost, "now/d")])]
fn times_are_of_the_timestamp(#[case] terms: &str, #[case] expected: &[Term]) {
    let query = parse(&format!("source=i {terms}")).expect("a query");
    assert_eq!(query.terms, expected);
}

#[test]
fn a_time_is_only_asked_for_with_an_equals_sign() {
    let query = parse("source=i earliest>1").expect("a query");
    let value = Value {
        text: "1".to_owned(),
        is_quoted: false,
        is_number: true,
    };
    let field = Term::Field("earliest".to_owned(), Comparison::Greater, value);
    assert_eq!(query.terms, [field]);
}

#[test]
fn a_search_in_brackets_has_its_own_terms() {
    let query = parse("source=i a | append [source=j latest=-1d]").expect("a query");
    let searches = query.commands[0].searches();
    assert_eq!(query.terms, [word("a")]);
    assert_eq!(searches[0].terms, [time(Comparison::AtMost, "now-1d")]);
}

#[rstest]
#[case::no_source("a b", syntax("<EOF>", "a b"))]
#[case::command("a | head 1", syntax("|", "a |"))]
#[case::two_in_a_group("source=i (a b)", syntax("b", "source=i (a b"))]
#[case::after_several_sources(
    "source=a, b source=i or",
    syntax("<EOF>", "source=a, b source=i or")
)]
#[case::a_source_after_or("source=i or source=a", syntax("or", "source=i or"))]
#[case::open_group("source=i (a", syntax("<EOF>", "source=i (a"))]
#[case::function("source=i match(t, 'a')", syntax(",", "source=i match(t,"))]
#[case::sum("source=i n+1=2", syntax("=", "source=i n+1="))]
#[case::no_value("source=i n=", syntax("<EOF>", "source=i n="))]
#[case::null("source=i n=null", syntax("null", "source=i n=null"))]
#[case::no_values("source=i n in ()", syntax(")", "source=i n in ()"))]
#[case::not_in("source=i n not in (1)", syntax("in", "source=i n not in"))]
#[case::text_in("source=i 'n' in (1)", syntax("in", "source=i 'n' in"))]
#[case::is("source=i n is 1", syntax("is", "source=i n is"))]
#[case::xor("source=i a xor b", syntax("xor", "source=i a xor"))]
#[case::minus("source=i a -b", syntax("-", "source=i a -"))]
#[case::nothing_after_or("source=i a or", syntax("<EOF>", "source=i a or"))]
#[case::nothing_after_not("source=i not", syntax("<EOF>", "source=i not"))]
#[case::no_time("source=i earliest=", syntax("<EOF>", "source=i earliest="))]
#[case::other_time(
    "source=i earliest=foo",
    invalid("[foo] is no time: expected one such as [-1d@d], [now] or [2026-01-31 12:00:00]")
)]
#[case::quoted_time("source=i latest='-1x'", invalid("Unsupported unit alias: x"))]
fn it_is_refused(#[case] query: &str, #[case] error: crate::sql::SqlError) {
    assert_eq!(parse(query), Err(error));
}
