use rstest::rstest;

use super::syntax::{Node, Occur, Operator, parse};

fn term(field: Option<&str>, text: &str) -> Node {
    Node::Term {
        field: field.map(str::to_owned),
        text: text.to_owned(),
        boost: None,
    }
}

fn words(words: &[&str]) -> Node {
    Node::Words {
        words: words.iter().map(ToString::to_string).collect(),
    }
}

fn occurs(text: &str, operator: Operator) -> Vec<Occur> {
    parse(text, operator, &|_, _| false)
        .unwrap()
        .into_iter()
        .map(|(occur, _)| occur)
        .collect()
}

#[rstest]
#[case::bare_or("a (b)", Operator::Or, vec![Occur::Should, Occur::Should])]
#[case::bare_and("a (b)", Operator::And, vec![Occur::Must, Occur::Must])]
#[case::words_or("a b", Operator::Or, vec![Occur::Should])]
#[case::words_and("a b", Operator::And, vec![Occur::Must])]
#[case::and_word("a AND b", Operator::Or, vec![Occur::Must, Occur::Must])]
#[case::and_symbols("a && b", Operator::Or, vec![Occur::Must, Occur::Must])]
#[case::or_under_and("a OR b", Operator::And, vec![Occur::Should, Occur::Should])]
#[case::modifiers("+a -b c", Operator::Or, vec![Occur::Must, Occur::MustNot, Occur::Should])]
#[case::not_word("a NOT b", Operator::Or, vec![Occur::Should, Occur::MustNot])]
#[case::bang("a !b", Operator::Or, vec![Occur::Should, Occur::MustNot])]
#[case::alone("a", Operator::And, vec![Occur::Alone])]
#[case::alone_in_a_group("(+a)", Operator::Or, vec![Occur::Alone])]
#[case::alone_with_an_operator("+a", Operator::Or, vec![Occur::Must])]
#[case::and_not("a AND NOT b", Operator::Or, vec![Occur::Must, Occur::MustNot])]
fn clauses_combine_as_lucenes_classic_parser(
    #[case] text: &str,
    #[case] operator: Operator,
    #[case] expected: Vec<Occur>,
) {
    assert_eq!(occurs(text, operator), expected);
}

#[test]
fn fields_groups_phrases_ranges_and_boosts_parse() {
    let parsed = parse(r#"status:active title:(quick fox)^2 "big dog"~3 age:[1 TO 5} n:>=10 _exists_:tag name:jo*n x\:y"#, Operator::Or, &|_, _| false)
        .unwrap();
    let nodes: Vec<Node> = parsed.into_iter().map(|(_, node)| node).collect();
    assert_eq!(nodes[0], term(Some("status"), "active"));
    assert_eq!(
        nodes[1],
        Node::Group {
            field: Some("title".into()),
            clauses: vec![(Occur::Should, words(&["quick", "fox"]))],
            boost: Some(2.0),
        }
    );
    assert_eq!(
        nodes[2],
        Node::Phrase {
            field: None,
            text: "big dog".into(),
            slop: 3,
            boost: None
        }
    );
    assert_eq!(
        nodes[3],
        Node::Range {
            field: Some("age".into()),
            lower: Some("1".into()),
            upper: Some("5".into()),
            include_lower: true,
            include_upper: false,
            boost: None,
        }
    );
    // A range only where its field is known.
    assert_eq!(nodes[4], term(Some("n"), ">=10"));
    assert_eq!(
        nodes[5],
        Node::Term {
            field: Some("_exists_".into()),
            text: "tag".into(),
            boost: None
        }
    );
    assert_eq!(
        nodes[6],
        Node::Pattern {
            field: Some("name".into()),
            pattern: "jo*n".into(),
            boost: None
        }
    );
    assert_eq!(nodes[7], term(None, "x:y"));
}

#[test]
fn a_star_is_everything_or_an_existing_field() {
    assert_eq!(
        parse("*^2", Operator::Or, &|_, _| false).unwrap()[0].1,
        Node::Exists {
            field: None,
            boost: Some(2.0)
        }
    );
    assert_eq!(
        parse("tag:*", Operator::Or, &|_, _| false).unwrap()[0].1,
        Node::Exists {
            field: Some("tag".into()),
            boost: None
        }
    );
    let range = parse("n:[* TO 3]", Operator::Or, &|_, _| false).unwrap();
    assert!(matches!(
        &range[0].1,
        Node::Range {
            lower: None,
            upper: Some(_),
            ..
        }
    ));
}

#[rstest]
#[case::dangling_and(
    "a AND",
    "Encountered \"<EOF>\": a clause is missing after an operator"
)]
#[case::open_group("(a b", "Encountered \"<EOF>\": expected \")\"")]
#[case::close_group("a b)", "Encountered \")\" at column 3")]
#[case::open_phrase("\"a b", "Lexical error: unterminated quoted string")]
#[case::range_without_to("n:[1 5]", "a range needs TO between its bounds")]
#[case::open_regex(
    "t:/fo+",
    "Lexical error at line 1, column 7.  Encountered: <EOF> after prefix \"/fo+\""
)]
fn malformed_strings_are_refused(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(
        parse(text, Operator::Or, &|_, _| false).unwrap_err(),
        expected
    );
}

#[test]
fn regular_expressions_keep_their_text_and_take_a_boost() {
    let parsed = parse(r"t:/fo[a-z] \/x/^2 /a b/~2 dog", Operator::Or, &|_, _| {
        false
    })
    .unwrap();
    let nodes: Vec<Node> = parsed.into_iter().map(|(_, node)| node).collect();

    assert_eq!(
        nodes,
        vec![
            Node::Regex {
                field: Some("t".into()),
                pattern: r"fo[a-z] \/x".into(),
                boost: Some(2.0),
            },
            Node::Regex {
                field: None,
                pattern: "a b".into(),
                boost: None,
            },
            term(None, "dog"),
        ]
    );
}

#[test]
fn a_tilde_makes_a_term_fuzzy_before_or_after_its_boost() {
    let parsed = parse(r"t:fox~ dog~1.5^2 cat^3~2 fo*~ ", Operator::Or, &|_, _| {
        false
    })
    .unwrap();
    let nodes: Vec<Node> = parsed.into_iter().map(|(_, node)| node).collect();

    let fuzzy = |field: Option<&str>, text: &str, similarity, boost| Node::Fuzzy {
        field: field.map(Into::into),
        text: text.into(),
        similarity,
        boost,
    };
    assert_eq!(
        nodes,
        vec![
            fuzzy(Some("t"), "fox", None, None),
            fuzzy(None, "dog", Some(1.5), Some(2.0)),
            fuzzy(None, "cat", Some(2.0), Some(3.0)),
            Node::Pattern {
                field: None,
                pattern: "fo*".into(),
                boost: None,
            },
        ]
    );
}

/// Words are a run up to the first one that an operator, a boost, a `~`, a wildcard or a field makes something else.
#[rstest]
#[case::all("a  b\\ c d", vec![words(&["a", "b c", "d"])])]
#[case::one_word("a", vec![term(None, "a")])]
#[case::operator_after("a b OR c d e", vec![term(None, "a"), term(None, "b"), term(None, "c"), words(&["d", "e"])])]
#[case::symbols_after("a b && c", vec![term(None, "a"), term(None, "b"), term(None, "c")])]
#[case::modifier_between("a b +c d e", vec![words(&["a", "b"]), term(None, "c"), words(&["d", "e"])])]
#[case::not_between("a b NOT c d", vec![words(&["a", "b"]), term(None, "c"), term(None, "d")])]
#[case::field_after("a b f:c d", vec![words(&["a", "b"]), term(Some("f"), "c"), term(None, "d")])]
#[case::star_after("a b *", vec![term(None, "a"), term(None, "b"), Node::Exists { field: None, boost: None }])]
fn neighbouring_words_parse_as_one_run(#[case] text: &str, #[case] expected: Vec<Node>) {
    let parsed = parse(text, Operator::Or, &|_, _| false).unwrap();
    let nodes: Vec<Node> = parsed.into_iter().map(|(_, node)| node).collect();
    assert_eq!(nodes, expected);
}
