use serde_json::{Value, json};

use super::{Counts, add, count, shown};
use crate::{
    aggs::{plan::resolve, request::Agg, tests::agg, weights},
    error::IndexError,
    mapping::Mappings,
};

fn counts(kind: &str, body: &Value) -> Result<Value, IndexError> {
    let types = [
        ("word", "keyword"),
        ("flag", "boolean"),
        ("size", "long"),
        ("at", "date"),
        ("from", "ip"),
        ("place", "geo_point"),
        ("shape", "geo_shape"),
        ("years", "integer_range"),
        ("list", "nested"),
    ];
    let fields = types.map(|(name, kind)| (name.to_owned(), json!({"type": kind})));
    let fields = Value::Object(fields.into_iter().collect());
    let mappings = Mappings::parse(&json!({"properties": fields})).unwrap();
    let aggs = [agg(kind, body).unwrap()];
    let plans = resolve(&aggs, &mappings, None)?;
    let mut counts = Counts::new();
    add(&mut counts, &aggs, &plans);
    Ok(json!(counts))
}

/// Each line of `counted.json` is an aggregation, its body and the kind of values under which OpenSearch 3.10.1 counts it.
#[test]
fn an_aggregation_counts_under_the_kind_of_its_values() {
    let listed: Vec<(String, Value, String)> =
        serde_json::from_str(include_str!("counted.json")).unwrap();
    let mut wrong = Vec::new();
    for (kind, body, values) in listed {
        match counts(&kind, &body) {
            Ok(counted) if counted == json!({kind.as_str(): {values: 1}}) => {}
            counted => wrong.push(json!([kind, body, counted.map_err(|error| error.reason)])),
        }
    }
    let refused = [("place", "geo_point"), ("shape", "geo_shape")].map(|(field, kind)| {
        let why = format!(
            "Field [{field}] of type [{kind}] is not supported for aggregation [cardinality]"
        );
        json!(["cardinality", {"field": field}, {"Err": why}])
    });
    assert_eq!(wrong, refused);
}

#[test]
fn aggregations_inside_others_count_too_and_hidden_ones_do_not() {
    let inner = json!({"filters": [{"match_all": {}}]});
    let mut outer = agg("filters", &inner).unwrap();
    let hidden = Agg {
        name: format!("{}m", weights::HIDDEN),
        ..agg("sum", &json!({"field": "size"})).unwrap()
    };
    outer.subs = vec![agg("avg", &json!({"field": "size"})).unwrap(), hidden];
    let mut counts = Counts::new();
    for _ in 0..2 {
        let aggs = [outer.clone()];
        let plans = resolve(&aggs, &Mappings::default(), None).unwrap();
        add(&mut counts, &aggs, &plans);
    }
    assert_eq!(
        json!(counts),
        json!({"filters": {"other": 2}, "avg": {"numeric": 2}})
    );
}

#[test]
fn what_a_search_counts_is_shown() {
    let aggs = [agg("avg", &json!({"field": "size"})).unwrap()];
    let plans = resolve(&aggs, &Mappings::default(), None).unwrap();
    count(&aggs, &plans);
    // Other tests may count at the same time.
    let shown = shown()["avg"]["numeric"].as_u64();
    assert!(shown.is_some_and(|count| count > 0), "{shown:?}");
}
