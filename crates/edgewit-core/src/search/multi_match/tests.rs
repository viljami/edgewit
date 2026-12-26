use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::error::ErrorKind;

fn parsed(body: &Value) -> Result<MultiMatch, IndexError> {
    match parse(&crate::json_tree::parse(&body.to_string()).unwrap())? {
        Query::MultiMatch(parsed) => Ok(parsed),
        other => panic!("not a multi_match query: {other:?}"),
    }
}

#[test]
fn reads_fields_with_boosts_and_every_parameter() {
    let parsed = parsed(&json!({
        "query": "quick fox", "fields": ["title^2", "body", "title^3", "b*"], "type": "most_fields",
        "tie_breaker": "0.3", "operator": "and", "minimum_should_match": "2", "analyzer": "simple", "slop": 1,
        "zero_terms_query": "all", "lenient": true, "boost": 2, "_name": "x"
    }))
    .unwrap();
    assert_eq!(parsed.query, json!("quick fox"));
    assert_eq!(
        parsed.fields,
        [
            ("body".to_owned(), 1.0),
            ("title".to_owned(), 3.0),
            ("b*".to_owned(), 1.0)
        ]
    );
    assert_eq!(parsed.kind, Type::MostFields);
    assert_eq!(parsed.tie_breaker, Some(0.3));
    assert_eq!(parsed.operator, Operator::And);
    assert_eq!(parsed.slop, 1);
    assert_eq!(parsed.lenient, Some(true));
    assert!(parsed.zero_terms_all);
}

#[test]
fn defaults_search_every_field_as_best_fields() {
    let parsed = parsed(&json!({"query": 5, "fields": "title"})).unwrap();
    assert_eq!(parsed.fields, [("title".to_owned(), 1.0)]);
    assert_eq!(parsed.kind, Type::BestFields);
    assert_eq!(parsed.tie_breaker, None);
    assert!(lenient(&MultiMatch {
        fields: Vec::new(),
        ..parsed.clone()
    }));
    assert!(!lenient(&parsed));
}

#[rstest]
#[case::no_text(json!({"fields": ["t"]}), ErrorKind::ParsingException, "No text specified for multi_match query")]
#[case::null_text(json!({"query": null}), ErrorKind::ParsingException, "[multi_match] unknown token [VALUE_NULL] after [query]")]
#[case::unknown_type(json!({"query": "x", "type": "PHRASE"}), ErrorKind::ParseException, "failed to parse [multi_match] query type [PHRASE]. unknown type.")]
#[case::fuzzy_cross_fields(json!({"query": "x", "fuzziness": 1, "type": "cross_fields"}), ErrorKind::ParsingException, "Fuzziness not allowed for type [cross_fields]")]
#[case::bad_boost(json!({"query": "x", "fields": ["t^abc"]}), ErrorKind::NumberFormatException, "For input string: \"abc\"")]
#[case::bad_tie_breaker(json!({"query": "x", "tie_breaker": "x"}), ErrorKind::NumberFormatException, "For input string: \"x\"")]
#[case::fuzzy_phrase(json!({"query": "x", "fuzziness": 1, "type": "phrase"}), ErrorKind::ParsingException, "Fuzziness not allowed for type [phrase]")]
#[case::cutoff_of_a_start(json!({"query": "x", "cutoff_frequency": 1, "type": "bool_prefix"}), ErrorKind::ParsingException, "[cutoff_frequency] not allowed for type [bool_prefix]")]
#[case::fuzzy_phrase_prefix(json!({"query": "x", "fuzziness": 1, "type": "phrase_prefix"}), ErrorKind::ParsingException, "Fuzziness not allowed for type [phrase_prefix]")]
#[case::slop_of_words(json!({"query": "x", "slop": 1, "type": "bool_prefix"}), ErrorKind::ParsingException, "[slop] not allowed for type [bool_prefix]")]
#[case::unknown(json!({"query": "x", "bogus": 1}), ErrorKind::ParsingException, "[multi_match] query does not support [bogus]")]
fn refused(#[case] body: Value, #[case] kind: ErrorKind, #[case] reason: &str) {
    let err = parsed(&body).unwrap_err();
    assert_eq!(err.kind, kind);
    assert_eq!(err.reason, reason);
}

/// The order of OpenSearch's `HashMap`; the boosts of a field that two patterns reach are multiplied.
#[test]
fn fields_come_in_the_order_of_a_java_map() {
    let text = json!({"type": "text"});
    let mappings =
        Mappings::parse(&json!({"properties": {"d": text, "f": text, "t": text}})).unwrap();
    let fields = [("f*", 2.0), ("t", 1.0), ("d", 1.0), ("f", 3.0)];
    let fields = fields.map(|(name, boost)| (name.to_owned(), boost));

    let expected = [("d", 1.0), ("t", 1.0), ("f", 6.0)];
    assert_eq!(
        expand(&mappings, &fields),
        expected.map(|(name, boost)| (name.to_owned(), boost))
    );
}

#[rstest]
#[case::none(0.0, None)]
#[case::whole(1.0, None)]
#[case::above_one(1.5, Some("tieBreakerMultiplier must be in [0, 1]"))]
#[case::below_zero(-0.5, Some("tieBreakerMultiplier must be in [0, 1]"))]
fn a_share_of_the_other_fields_is_at_most_whole(#[case] share: f32, #[case] why: Option<&str>) {
    assert_eq!(too_high(Some(share)).as_deref(), why);
}
