use std::collections::BTreeSet;

use edgewit_core::mapping::Mappings;
use serde_json::{Value, json};

use super::{body, dates, issues};
use crate::definition::Definition;

fn transform(groups: &Value, aggregations: &Value) -> Definition {
    let transform = json!({
        "schedule": {"interval": {"period": 1, "unit": "Minutes"}},
        "description": "", "source_index": "s", "target_index": "t", "page_size": 10,
        "groups": groups, "aggregations": aggregations,
    });
    Definition::parse(&json!({ "transform": transform }), 0).unwrap()
}

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "at": {"type": "date"}, "k": {"type": "keyword"}, "n": {"type": "long"}, "x": {"type": "text"}
    }}))
    .unwrap()
}

/// The words of OpenSearch 3.10.1.
#[test]
fn a_field_that_is_missing_or_does_not_fit_is_named() {
    let groups = json!([
        {"terms": {"source_field": "k"}},
        {"terms": {"source_field": "x"}},
        {"histogram": {"source_field": "zz", "interval": 1}},
    ]);
    let transform = transform(&groups, &json!({}));
    let found: Vec<String> = issues(&transform, "s", &mappings()).collect();
    assert_eq!(
        found,
        [
            "Cannot find field [x] that can be grouped as [terms] in [s].",
            "Cannot find field [zz] that can be grouped as [histogram] in [s].",
        ]
    );
}

#[test]
fn times_stay_dates_in_the_target() {
    let groups = json!([
        {"terms": {"source_field": "at", "target_field": "when"}},
        {"terms": {"source_field": "k"}},
        {"date_histogram": {"source_field": "at", "target_field": "day", "fixed_interval": "1d"}},
    ]);
    let aggregations = json!({
        "first": {"min": {"field": "at"}}, "last": {"max": {"field": "at"}},
        "mean": {"avg": {"field": "at"}}, "most": {"max": {"field": "n"}},
        "times": {"value_count": {"field": "at"}},
    });
    let transform = transform(&groups, &aggregations);
    let names = ["first", "last", "mean", "when"].map(str::to_owned);
    assert_eq!(dates(&transform, &mappings()), BTreeSet::from(names));
}

#[test]
fn a_target_has_keywords_for_strings() {
    let date = json!({"type": "date", "format": "strict_date_optional_time||epoch_millis"});
    assert_eq!(
        body(&BTreeSet::from(["when".to_owned()])),
        json!({"mappings": {
            "_meta": {"schema_version": 1},
            "dynamic_templates": [
                {"strings": {"match_mapping_type": "string", "mapping": {"type": "keyword"}}}
            ],
            "properties": {"when": date},
        }})
    );
}
