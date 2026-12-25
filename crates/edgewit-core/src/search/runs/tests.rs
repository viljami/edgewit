use rstest::rstest;
use serde_json::json;

use super::*;

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "f": {"type": "search_as_you_type"},
        "docs": {"type": "search_as_you_type", "index_options": "docs"},
        "off": {"type": "search_as_you_type", "index": false},
        "t": {"type": "text"},
    }}))
    .unwrap()
}

fn places(field: &str, words: &[(&str, u32)], slop: u32) -> Places {
    let places = words.iter().map(|(words, position)| Place {
        words: words.split('|').map(str::to_owned).collect(),
        position: *position,
    });
    Places {
        field: field.to_owned(),
        places: places.collect(),
        slop,
        max_expansions: None,
        boost: 2.0,
    }
}

const FOUR: &[(&str, u32)] = &[("a", 0), ("b|B", 1), ("c", 2), ("d", 3)];

#[rstest]
#[case::two("f", &FOUR[..2], 0, "f._2gram", &[("a b|a B", 0)])]
#[case::four("f", FOUR, 0, "f._3gram", &[("a b c|a B c", 0), ("b c d|B c d", 1)])]
#[case::one("f", &FOUR[..1], 0, "f", &FOUR[..1])]
#[case::loose("f", FOUR, 1, "f", FOUR)]
#[case::with_a_gap("f", &[("a", 0), ("b", 2)], 0, "f", &[("a", 0), ("b", 2)])]
#[case::of_runs("f._2gram", FOUR, 0, "f._2gram", FOUR)]
#[case::without_positions("docs", FOUR, 0, "docs", FOUR)]
#[case::not_indexed("off", FOUR, 0, "off", FOUR)]
#[case::text("t", FOUR, 0, "t", FOUR)]
fn phrases_are_looked_up_as_runs(
    #[case] field: &str,
    #[case] words: &[(&str, u32)],
    #[case] slop: u32,
    #[case] on: &str,
    #[case] expected: &[(&str, u32)],
) {
    let found = phrase(&mappings(), places(field, words, slop));
    assert_eq!(
        format!("{found:?}"),
        format!("{:?}", places(on, expected, slop))
    );
}

fn pattern(field: &str, kind: Kind, value: &str) -> TermPattern {
    TermPattern {
        field: field.to_owned(),
        kind,
        value: value.to_owned(),
        case_insensitive: false,
        rewrite: None,
        boost: 3.0,
    }
}

/// `prefix` gives each hit its boost, except on the starts themselves.
#[rstest]
#[case::whole("f", "qu", Some(true))]
#[case::runs("f._3gram", "quick b", Some(true))]
#[case::starts("f._index_prefix", "qu", Some(false))]
#[case::too_long("f", "abcdefghijklmnopqrstu", None)]
#[case::text("t", "qu", None)]
#[case::runs_that_are_not_indexed("off._2gram", "qu", None)]
fn a_start_is_one_term(
    #[case] field: &str,
    #[case] value: &str,
    #[case] is_constant: Option<bool>,
) {
    let query = pattern(field, Kind::Prefix, value);
    let term = |boost: f32| Query::Term {
        field: "f._index_prefix".to_owned(),
        value: value.into(),
        boost,
    };
    let shown = |query: Option<Query>| format!("{query:?}");
    let mappings = mappings();
    assert_eq!(
        shown(weighed(&mappings, &query)),
        shown(is_constant.map(|_| term(3.0)))
    );
    let expected = is_constant.map(|is_constant| {
        if is_constant {
            Query::ConstantScore {
                filter: Box::new(term(1.0)),
                boost: 3.0,
            }
        } else {
            term(3.0)
        }
    });
    assert_eq!(shown(starting(&mappings, &query)), shown(expected));
    assert!(weighed(&mappings, &pattern(field, Kind::Wildcard, value)).is_none());
}

/// Every start is one of the empty text, and capitals are ignored word by word.
#[rstest]
#[case::nothing("", false, Kind::Prefix)]
#[case::any_capitals("qu", true, Kind::Term)]
fn other_starts_are_patterns(#[case] value: &str, #[case] any: bool, #[case] kind: Kind) {
    let query = TermPattern {
        case_insensitive: any,
        ..pattern("f", Kind::Prefix, value)
    };
    let Some(Query::TermPattern(found)) = starting(&mappings(), &query) else {
        panic!("no pattern");
    };
    let expected = TermPattern {
        case_insensitive: any,
        ..pattern("f._index_prefix", kind, value)
    };
    assert_eq!(found, expected);
}

#[rstest]
#[case::open("brow*", Some("brow"))]
#[case::everything("*", Some(""))]
#[case::escaped(r"a\*b*", Some("a*b"))]
#[case::escaped_end(r"brow\*", None)]
#[case::closed("brown", None)]
#[case::twice("b*w*", None)]
#[case::one_character("br?w*", None)]
fn an_open_end_is_a_prefix(#[case] value: &str, #[case] start: Option<&str>) {
    let query = pattern("f", Kind::Wildcard, value);
    let expected = match start {
        Some(start) => pattern("f", Kind::Prefix, start),
        None => query.clone(),
    };
    assert_eq!(open_ended(query), expected);
}
