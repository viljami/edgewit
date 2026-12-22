use serde_json::json;

use super::*;
use crate::settings::IndexSettings;

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "title": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
        "o": {"properties": {"inner": {"type": "nested", "properties": {"n": {"type": "long"}}}}},
    }}))
    .unwrap()
}

fn limits(settings: &serde_json::Value) -> Limits {
    IndexSettings::parse(settings).unwrap().limits
}

#[test]
fn raised_limits_name_only_what_is_too_low() {
    let low = limits(&json!({
        "mapping.total_fields.limit": 2, "mapping.depth.limit": 1, "mapping.nested_fields.limit": 0,
    }));

    let raised = mappings().raised_limits(&low);

    assert_eq!(
        raised,
        [
            ("index.mapping.total_fields.limit", 5),
            ("index.mapping.depth.limit", 3),
            ("index.mapping.nested_fields.limit", 1),
        ]
    );
    assert_eq!(mappings().raised_limits(&Limits::default()), []);
}

#[test]
fn mappings_fit_their_raised_limits_exactly() {
    let exact = json!({
        "mapping.total_fields.limit": 5, "mapping.depth.limit": 3, "mapping.nested_fields.limit": 1,
    });
    assert_eq!(mappings().check_limits(&limits(&exact)), Ok(()));
}

#[test]
fn a_follower_takes_its_leaders_mappings_whatever_its_limits() {
    let update = MappingUpdate::parse(&json!({"properties": {"extra": {"type": "long"}}})).unwrap();
    let mut index = IndexMeta {
        mappings: mappings(),
        ..IndexMeta::new("follower").unwrap()
    };
    index.settings.limits = limits(&json!({"mapping.total_fields.limit": 5}));

    let refused = index.clone().merge_mappings(&update).unwrap_err();
    assert_eq!(
        refused.reason,
        "Limit of total fields [5] has been exceeded"
    );
    index.settings.follower_of = Some("leader".to_owned());

    assert_eq!(index.merge_mappings(&update), Ok(()));
}
