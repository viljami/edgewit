use rstest::rstest;
use serde_json::{Value, json};

use super::{Kind, Mappings, Range, TermPattern, pattern, range};
use crate::{create_body::CreateBody, search::lucene_regex::Rules};

/// `n` spells out `&` and lowercases; `k` is plain.
fn mappings() -> Mappings {
    let body = json!({
        "settings": {"analysis": {
            "char_filter": {"and": {"type": "mapping", "mappings": ["&=>AND", "ab=>x", "*=>star", "?=>mark"]}},
            "normalizer": {"n": {"char_filter": ["and"], "filter": ["lowercase"]}},
        }},
        "mappings": {"properties": {
            "n": {"type": "keyword", "normalizer": "n"},
            "k": {"type": "keyword"},
        }},
    });
    CreateBody::parse(body.to_string().as_bytes())
        .unwrap()
        .mappings
}

#[rstest]
#[case::wildcards_stay("n", Kind::Wildcard, "A*?B", "a*?b")]
#[case::ends("n", Kind::Wildcard, "*A&", "*aand")]
#[case::escaped_letters_stay("n", Kind::Wildcard, "A\\B\\*C", "a\\B\\*c")]
#[case::text_is_normalized_apart("n", Kind::Wildcard, "a*b ab", "a*b x")]
#[case::escape_at_the_end("n", Kind::Wildcard, "A*B\\", "a*b\\")]
#[case::prefix("n", Kind::Prefix, "A&*", "aandstar")]
#[case::regexp("n", Kind::Regexp(Rules::default()), "\\W[A&]", "\\w[aand]")]
#[case::plain_field("k", Kind::Wildcard, "A&*", "A&*")]
fn a_pattern_is_normalized(
    #[case] field: &str,
    #[case] kind: Kind,
    #[case] value: &str,
    #[case] expected: &str,
) {
    let query = TermPattern {
        kind,
        field: field.to_owned(),
        value: value.to_owned(),
        case_insensitive: false,
        rewrite: None,
        boost: 2.0,
    };

    let expected = TermPattern {
        value: expected.to_owned(),
        ..query.clone()
    };
    assert_eq!(*pattern(&mappings(), &query), expected);
}

#[rstest]
#[case::normalized("n", [json!("aandb"), json!("7"), json!("c"), json!("d")])]
#[case::plain_field("k", [json!("A&B"), json!(7), json!("C"), json!("D")])]
fn a_range_is_normalized(#[case] field: &str, #[case] expected: [Value; 4]) {
    let query = Range {
        field: field.to_owned(),
        gte: Some(json!("A&B")),
        gt: Some(json!(7)),
        lte: Some(json!("C")),
        lt: Some(json!("D")),
        ..Range::default()
    };
    let mappings = mappings();

    let range = range(&mappings, &query);

    let bounds = [&range.gte, &range.gt, &range.lte, &range.lt].map(|bound| bound.clone().unwrap());
    assert_eq!(bounds, expected);
}
