use rstest::rstest;

use super::{MAX_NESTING, Token, tokens, too_deep};

fn name(text: &str) -> Token {
    Token::Name(text.to_owned())
}

#[rstest]
#[case::select("SELECT o.x FROM sq*", vec![name("SELECT"), name("o.x"), name("FROM"), name("sq*")])]
#[case::strings(r#"'it''s' "a""#, vec![Token::Text("it's".into()), Token::Text("a".into())])]
#[case::negative("n > -3", vec![name("n"), Token::Symbol(">"), Token::Number("-3".into())])]
#[case::quoted("`my-index`", vec![Token::Quoted("my-index".into())])]
#[case::quoted_parts("`a b`.`c`", vec![Token::Quoted("a b.c".into())])]
#[case::a_quoted_first_part("`a b`.c", vec![Token::Quoted("a b.c".into())])]
#[case::a_quoted_last_part("a.`b c`", vec![Token::Quoted("a.b c".into())])]
#[case::a_quoted_alias("a `b`", vec![Token::Name("a".into()), Token::Quoted("b".into())])]
#[case::symbols("n>=1.5 <> !=(", vec![
    name("n"), Token::Symbol(">="), Token::Number("1.5".into()), Token::Symbol("<>"), Token::Symbol("!="),
    Token::Symbol("("),
])]
#[case::exponents("1.5e3 2E-1 3e", vec![
    Token::Number("1.5e3".into()), Token::Number("2E-1".into()), Token::Number("3".into()), name("e"),
])]
#[case::a_remainder("n%2", vec![name("n"), Token::Symbol("%"), Token::Number("2".into())])]
#[case::escaped_quotes(r#"'it\'s' "a\"b""#, vec![Token::Text("it's".into()), Token::Text("a\"b".into())])]
#[case::an_escaped_escape(r"'a\\b'", vec![Token::Text(r"a\b".into())])]
#[case::an_expression(r"'\d+\%'", vec![Token::Text(r"\d+\%".into())])]
#[case::no_escape_in_a_name(r"`a\`", vec![Token::Quoted(r"a\".into())])]
#[case::a_pattern("SHOW TABLES LIKE a%", vec![name("SHOW"), name("TABLES"), name("LIKE"), name("a%")])]
fn tokens_are_read(#[case] sql: &str, #[case] expected: Vec<Token>) {
    let read: Vec<Token> = tokens(sql)
        .unwrap_or_default()
        .into_iter()
        .map(|(token, _)| token)
        .collect();

    assert_eq!(read, expected);
}

#[rstest]
#[case::name("<<ITEM>>.a", 1)]
#[case::no_name("<<>>", 3)]
#[case::one_end("<<a>", 4)]
fn a_placeholder_is_a_name_between_two_brackets(#[case] text: &str, #[case] parts: usize) {
    assert_eq!(tokens(text).map(|read| read.len()), Ok(parts));
}

#[rstest]
#[case::open_string("SELECT 'a", 7)]
#[case::open_escape(r"SELECT 'a\", 7)]
#[case::unknown("SELECT #", 7)]
fn bad_characters_are_placed(#[case] sql: &str, #[case] at: usize) {
    assert_eq!(tokens(sql), Err(at));
}

/// `count` copies of `part`, joined by `join`.
fn repeated(part: &str, join: &str, count: usize) -> String {
    vec![part; count].join(join)
}

#[rstest]
#[case::parentheses(format!("{}1{}", "(".repeat(MAX_NESTING), ")".repeat(MAX_NESTING)), false)]
#[case::one_parenthesis_more(format!("{}1{}", "(".repeat(MAX_NESTING + 1), ")".repeat(MAX_NESTING + 1)), true)]
#[case::ors(format!("a = 1 OR {}", repeated("a = 1", " or ", MAX_NESTING / 2)), true)]
#[case::ands_and_nots(repeated("NOT b", " AnD ", MAX_NESTING / 2 + 1), true)]
#[case::xors(format!("a{}", " xor a".repeat(MAX_NESTING + 1)), true)]
#[case::plus(format!("1{}", " + 1".repeat(MAX_NESTING + 1)), true)]
#[case::commas_and_closes(format!("f({})", repeated("1", ",", MAX_NESTING + 1)) + &")".repeat(MAX_NESTING), false)]
#[case::other_names(repeated("ORDER", " ", MAX_NESTING + 1), false)]
fn nesting_counts_operators_and_open_parentheses(#[case] sql: String, #[case] deep: bool) {
    let read = tokens(&sql).expect("the statement lexes");
    assert_eq!(too_deep(&read), deep);
}
