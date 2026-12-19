use rstest::rstest;

use super::{Token, tokens};

fn name(text: &str) -> Token {
    Token::Name(text.to_owned())
}

#[rstest]
#[case::select("SELECT o.x FROM sq*", vec![name("SELECT"), name("o.x"), name("FROM"), name("sq*")])]
#[case::strings(r#"'it''s' "a""#, vec![Token::Text("it's".into()), Token::Text("a".into())])]
#[case::negative("n > -3", vec![name("n"), Token::Symbol(">"), Token::Number("-3".into())])]
#[case::quoted("`my-index`", vec![Token::Quoted("my-index".into())])]
#[case::symbols("n>=1.5 <> !=(", vec![
    name("n"), Token::Symbol(">="), Token::Number("1.5".into()), Token::Symbol("<>"), Token::Symbol("!="),
    Token::Symbol("("),
])]
fn tokens_are_read(#[case] sql: &str, #[case] expected: Vec<Token>) {
    let read: Vec<Token> = tokens(sql)
        .unwrap_or_default()
        .into_iter()
        .map(|(token, _)| token)
        .collect();

    assert_eq!(read, expected);
}

#[rstest]
#[case::open_string("SELECT 'a", 7)]
#[case::unknown("SELECT #", 7)]
fn bad_characters_are_placed(#[case] sql: &str, #[case] at: usize) {
    assert_eq!(tokens(sql), Err(at));
}
