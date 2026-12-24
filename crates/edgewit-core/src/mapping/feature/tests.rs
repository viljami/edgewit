use rstest::rstest;
use serde_json::{Value, json};

use super::is_feature;
use crate::mapping::{FieldType, MappingUpdate, Mappings};

const TYPES: [&str; 2] = ["rank_feature", "rank_features"];

fn mapped(field: &Value) -> Mappings {
    Mappings::parse(&json!({"properties": {"f": field}})).unwrap()
}

#[test]
fn both_types_hold_features() {
    assert!(is_feature(&FieldType::RankFeature));
    assert!(is_feature(&FieldType::RankFeatures));
    assert!(!is_feature(&FieldType::Float));
}

#[rstest]
#[case::unsaid(json!({}), false)]
#[case::more_is_better(json!({"positive_score_impact": true}), false)]
#[case::less_is_better(json!({"positive_score_impact": false}), true)]
#[case::as_a_text(json!({"positive_score_impact": "false"}), true)]
fn less_is_better_when_the_mapping_says_so(#[case] more: Value, #[case] expected: bool) {
    for kind in TYPES {
        let mut field = more.clone();
        field["type"] = kind.into();
        assert_eq!(mapped(&field).is_inverse("f"), expected, "{kind}");
    }
}

/// OpenSearch reads these and forgets them.
#[rstest]
fn parameters_without_effect_are_not_shown(
    #[values("boost", "doc_values", "index", "index_options", "similarity", "store")] param: &str,
) {
    let plain = mapped(&json!({"type": "rank_feature"}));
    let given = mapped(&json!({"type": "rank_feature", param: true}));
    assert_eq!(given, plain);
}

#[rstest]
#[case::null("positive_score_impact", Value::Null)]
#[case::no_flag("positive_score_impact", json!("no"))]
#[case::unknown("coerce", json!(true))]
fn other_parameters_are_refused(#[case] param: &str, #[case] value: Value) {
    for kind in TYPES {
        let field = json!({"type": kind, param: value});
        assert!(Mappings::parse(&json!({"properties": {"f": field}})).is_err());
    }
}

#[rstest]
#[case::the_same(json!({"positive_score_impact": false}), true)]
#[case::the_other(json!({}), false)]
fn what_is_better_stays(#[case] more: Value, #[case] fits: bool) {
    for kind in TYPES {
        let mut mappings = mapped(&json!({"type": kind, "positive_score_impact": false}));
        let mut field = more.clone();
        field["type"] = kind.into();
        let update = MappingUpdate::parse(&json!({"properties": {"f": field}})).unwrap();
        assert_eq!(mappings.merge(&update).is_ok(), fits, "{kind}");
    }
}

#[test]
fn a_change_of_what_is_better_is_named() {
    let mut mappings = mapped(&json!({"type": "rank_feature"}));
    let field = json!({"type": "rank_feature", "positive_score_impact": false});
    let update = MappingUpdate::parse(&json!({"properties": {"f": field}})).unwrap();
    let refused = mappings.merge(&update).unwrap_err();
    let why = "Cannot update parameter [positive_score_impact] from [true] to [false]";
    assert!(refused.reason.contains(why), "{}", refused.reason);
}

#[test]
fn parameters_of_every_field_are_kept() {
    let field = json!({"type": "rank_features", "copy_to": ["g"], "meta": {"unit": "clicks"}});
    let shown = mapped(&field).render();
    assert_eq!(shown["properties"]["f"], field);
}
