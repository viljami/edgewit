//! `normalizer` and `split_queries_on_whitespace` of `keyword` fields. The errors for wrong values are in the compat tests
//! (`normalizers.rs`).

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    create_body::CreateBody,
    mapping::{MappingUpdate, Mappings},
};

/// An index where `n` lowercases, `up` writes capitals and splits, `split` only splits, and `k` is plain.
fn mappings() -> Mappings {
    let body = json!({
        "settings": {"analysis": {"normalizer": {
            "low": {"filter": "lowercase"},
            "up": {"filter": "uppercase"},
        }}},
        "mappings": {"properties": {
            "n": {"type": "keyword", "normalizer": "low"},
            "up": {"type": "keyword", "normalizer": "up", "split_queries_on_whitespace": true},
            "split": {"type": "keyword", "split_queries_on_whitespace": "true"},
            "lc": {"type": "keyword", "normalizer": "lowercase", "split_queries_on_whitespace": true},
            "k": {"type": "keyword", "normalizer": "default", "split_queries_on_whitespace": false},
        }},
    });
    CreateBody::parse(body.to_string().as_bytes())
        .unwrap()
        .mappings
}

fn updated(update: &Value) -> Result<Mappings, String> {
    let mut mappings = mappings();
    let update = MappingUpdate::parse(&json!({"properties": update})).unwrap();
    mappings.merge(&update).map_err(|error| error.reason)?;
    Ok(mappings)
}

#[rstest]
#[case::whole("n", "a B", &["a b"])]
#[case::split_and_normalized("up", "a B", &["A", "B"])]
#[case::split_only("split", "a B", &["a", "B"])]
#[case::the_built_in_one_never_splits("lc", "a B", &["a b"])]
#[case::plain("k", "a B", &[])]
fn a_query_text_is_analyzed(#[case] field: &str, #[case] text: &str, #[case] expected: &[&str]) {
    let analyzer = mappings().keyword_analyzer(field);
    let tokens = analyzer.map(|analyzer| analyzer.analyze(text));

    let tokens = tokens.unwrap_or_default();
    let terms: Vec<&str> = tokens.iter().map(|token| token.text.as_str()).collect();
    assert_eq!(terms, expected);
}

#[rstest]
#[case::normalized("n", "ab")]
#[case::plain("k", "aB")]
#[case::split("split", "aB")]
#[case::unmapped("zz", "aB")]
fn a_value_is_normalized(#[case] field: &str, #[case] expected: &str) {
    assert_eq!(mappings().normalize(field, "aB".to_owned()), expected);
}

#[test]
fn defaults_are_not_shown() {
    let shown = mappings().render();

    let shown = &shown["properties"];
    assert_eq!(shown["k"], json!({"type": "keyword"}));
    assert_eq!(
        shown["split"],
        json!({"type": "keyword", "split_queries_on_whitespace": true})
    );
    assert_eq!(shown["n"], json!({"type": "keyword", "normalizer": "low"}));
}

#[rstest]
#[case::left_out(json!({"up": {"type": "keyword", "normalizer": "up"}}), "up", "a B", &["A B"])]
#[case::given(json!({"n": {"type": "keyword", "normalizer": "low", "split_queries_on_whitespace": true}}), "n", "a B", &["a", "b"])]
#[case::new_field(json!({"new": {"type": "keyword", "normalizer": "up"}}), "new", "a B", &["A B"])]
fn an_update_changes_whether_queries_split(
    #[case] update: Value,
    #[case] field: &str,
    #[case] text: &str,
    #[case] expected: &[&str],
) {
    let analyzer = updated(&update).unwrap().keyword_analyzer(field).unwrap();

    let tokens = analyzer.analyze(text);
    let terms: Vec<&str> = tokens.iter().map(|token| token.text.as_str()).collect();
    assert_eq!(terms, expected);
}

#[rstest]
#[case::left_out(json!({"n": {"type": "keyword"}}), "Mapper for [n] conflicts with existing mapper:\n\tCannot update parameter [normalizer] from [low] to [default]")]
#[case::another(json!({"n": {"type": "keyword", "normalizer": "up"}}), "Mapper for [n] conflicts with existing mapper:\n\tCannot update parameter [normalizer] from [low] to [up]")]
#[case::first_one(json!({"k": {"type": "keyword", "normalizer": "up"}}), "Mapper for [k] conflicts with existing mapper:\n\tCannot update parameter [normalizer] from [default] to [up]")]
#[case::with_others(json!({"k": {"type": "keyword", "normalizer": "up", "index": false}}), "Mapper for [k] conflicts with existing mapper:\n\tCannot update parameter [index] from [true] to [false]\n\tCannot update parameter [normalizer] from [default] to [up]")]
#[case::unknown_before_changed(json!({"n": {"type": "keyword", "normalizer": "zz"}}), "normalizer [zz] not found for field [n]")]
fn an_update_keeps_the_normalizer(#[case] update: Value, #[case] reason: &str) {
    assert_eq!(updated(&update).unwrap_err(), reason);
}

#[test]
fn a_flag_is_true_or_false() {
    let error = Mappings::parse(&json!({"properties": {
        "f": {"type": "keyword", "split_queries_on_whitespace": "yes"},
    }}))
    .unwrap_err();

    assert_eq!(
        error.reason,
        "Failed to parse value [yes] as only [true] or [false] are allowed."
    );
}
