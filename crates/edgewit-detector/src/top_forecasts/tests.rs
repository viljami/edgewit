use rstest::rstest;

use super::*;
use crate::definition::Purpose;

fn forecaster(categories: &Value) -> Definition {
    let body = json!({
        "name": "f", "time_field": "t", "indices": ["i"], "horizon": 24, "category_field": categories,
        "feature_attributes": [{"feature_id": "x", "feature_name": "x", "aggregation_query": {"a": {}}}],
        "forecast_interval": {"period": {"interval": 1, "unit": "Minutes"}}
    });
    Definition::of(Purpose::Forecast, &body).expect("a forecaster")
}

/// What `more` wants with a ready-made query.
fn body(more: &Value) -> Value {
    let mut body = json!({
        "filter_by": "BUILD_IN_QUERY", "build_in_query": "MAX_VALUE_WITHIN_THE_HORIZON", "forecast_from": 1000
    });
    for (name, value) in more.as_object().into_iter().flatten() {
        body[name] = value.clone();
    }
    body
}

fn top(more: &Value, trial: Option<&str>) -> Result<TopForecasts, Refusal> {
    let forecaster = forecaster(&json!(["host", "port"]));
    TopForecasts::new(Wanted::parse(&body(more))?, ("f1", &forecaster), trial)
}

fn relation(kind: &str) -> Value {
    json!({
        "build_in_query": "distance_to_threshold_value", "threshold": 80, "relation_to_threshold": kind
    })
}

#[rstest]
#[case::surest(
    "MIN_CONFIDENCE_INTERVAL_WIDTH",
    "min",
    "confidence_interval_width",
    "asc"
)]
#[case::vaguest(
    "MAX_CONFIDENCE_INTERVAL_WIDTH",
    "max",
    "confidence_interval_width",
    "desc"
)]
#[case::lowest("MIN_VALUE_WITHIN_THE_HORIZON", "min", "forecast_value", "asc")]
#[case::highest("MAX_VALUE_WITHIN_THE_HORIZON", "max", "forecast_value", "desc")]
fn a_ready_made_query_orders_the_entities(
    #[case] query: &str,
    #[case] kind: &str,
    #[case] field: &str,
    #[case] order: &str,
) {
    let search = top(&json!({"build_in_query": query, "size": 3}), None);
    let search = search.expect("a search").search();
    let terms = &search["aggregations"]["term_agg"];
    assert_eq!(
        terms["terms"],
        json!({"field": "entity_id", "size": 3, "order": [{query: order}]})
    );
    assert_eq!(
        terms["aggregations"][query],
        json!({kind: {"field": field}})
    );
    let mut filter = json!([
        {"range": {"data_end_time": {"gte": 1000, "lt": 61_000}}},
        {"exists": {"field": "forecast_value"}},
        {"term": {"forecaster_id": "f1"}}
    ]);
    if field == "confidence_interval_width" {
        let filters = filter.as_array_mut().expect("a list");
        filters.push(json!({"term": {"horizon_index": 24}}));
    }
    assert_eq!(
        search["query"]["bool"],
        json!({"filter": filter, "must_not": [{"exists": {"field": "task_id"}}]})
    );
}

#[rstest]
#[case::above("GREATER_THAN", "gt", "max", "desc")]
#[case::from("greater_than_or_equal_to", "gte", "max", "desc")]
#[case::below("LESS_THAN", "lt", "min", "asc")]
#[case::up_to("LESS_THAN_OR_EQUAL_TO", "lte", "min", "asc")]
fn a_threshold_filters_the_forecasts(
    #[case] kind: &str,
    #[case] operator: &str,
    #[case] metric: &str,
    #[case] order: &str,
) {
    const NAME: &str = "DISTANCE_TO_THRESHOLD_VALUE";
    let search = top(&relation(kind), None).expect("a search").search();
    assert_eq!(
        search["query"]["bool"]["filter"][3],
        json!({"range": {"forecast_value": {operator: 80}}})
    );
    let terms = &search["aggregations"]["term_agg"];
    assert_eq!(terms["terms"]["order"], json!([{NAME: order}]));
    assert_eq!(
        terms["aggregations"][NAME],
        json!({metric: {"field": "forecast_value"}})
    );
}

#[test]
fn a_trial_and_own_aggregations_can_be_asked_for() {
    let own = json!({
        "filter_by": "CUSTOM_QUERY", "build_in_query": null, "run_once": true, "split_by": "port",
        "filter_query": {"match_all": {}},
        "subaggregations": [
            {"aggregation_query": {"high": {"max": {"field": "forecast_value"}}}, "order": "DESC"},
            {"aggregation_query": {"low": {"min": {"field": "forecast_value"}}}}
        ]
    });
    let search = top(&own, Some("t1")).expect("a search").search();
    let filter = &search["query"]["bool"]["filter"];
    assert_eq!(filter[3], json!({"match_all": {}}));
    assert_eq!(filter[4], json!({"term": {"task_id": "t1"}}));
    assert!(search["query"]["bool"].get("must_not").is_none());
    let terms = &search["aggregations"]["term_agg"]["terms"];
    assert_eq!(terms["order"], json!([{"high": "desc"}, {"low": "asc"}]));
    assert_eq!(terms["size"], 5);
    assert_eq!(terms["script"]["params"], json!({"categoryField": "port"}));
    let named = top(&json!({"run_once": true, "task_id": "t2"}), None);
    let search = named.expect("a search").search();
    assert_eq!(
        search["query"]["bool"]["filter"][3],
        json!({"term": {"task_id": "t2"}})
    );
}

#[rstest]
#[case::no_filter(json!({"filter_by": null}), 400, "Validation Failed: 1: Must set filter_by;")]
#[case::other_filter(json!({"filter_by": "zz"}), 400, "No enum constant org.opensearch.forecast.model.FilterBy.ZZ")]
#[case::no_time(json!({"forecast_from": null}), 400, "Validation Failed: 1: Must set forecast_from with epoch of milliseconds;")]
#[case::other_query(json!({"build_in_query": "ZZ"}), 400, "No enum constant org.opensearch.forecast.transport.BuildInQuery.ZZ")]
#[case::no_query(
    json!({"build_in_query": null}), 400,
    "If 'filter_by' is set to BUILD_IN_QUERY, a 'build_in_query' type must be provided. Otherwise, 'build_in_query' \
     should not be given."
)]
#[case::no_threshold(
    json!({"build_in_query": "DISTANCE_TO_THRESHOLD_VALUE"}), 400,
    "Validation Failed: 1: Must set threshold and relation_to_threshold, but get null and null;"
)]
#[case::no_relation(
    json!({"build_in_query": "DISTANCE_TO_THRESHOLD_VALUE", "threshold": 80.5}), 400,
    "Validation Failed: 1: Must set threshold and relation_to_threshold, but get 80.5 and null;"
)]
#[case::threshold_of_text(
    json!({"build_in_query": "DISTANCE_TO_THRESHOLD_VALUE", "threshold": "a", "relation_to_threshold": "LESS_THAN"}),
    400, "[threshold] must be a number"
)]
#[case::no_aggregations(
    json!({"filter_by": "CUSTOM_QUERY", "build_in_query": null}), 400,
    "Validation Failed: 1: Must set subaggregations;"
)]
#[case::other_order(
    json!({"filter_by": "CUSTOM_QUERY", "build_in_query": null, "subaggregations": [
        {"aggregation_query": {"a": {}}, "order": "up"}
    ]}), 400, "No enum constant org.opensearch.timeseries.model.Order.up"
)]
#[case::empty_aggregation(
    json!({"filter_by": "CUSTOM_QUERY", "build_in_query": null, "subaggregations": [{"order": "ASC"}]}), 400,
    "[aggregation_query] must have an aggregation"
)]
#[case::task(json!({"task_id": "t"}), 400, "Validation Failed: 1: task id must not be set when run_once is false;")]
#[case::other_category(json!({"split_by": "host,zz"}), 400, "Category field zz doesn't exist for forecaster ID f1")]
#[case::never_tried(json!({"run_once": true}), 404, "No latest run once tasks found for forecaster ID f1")]
#[case::many(json!({"size": 51}), 400, "Size cannot exceed 50")]
#[case::none(json!({"size": 0}), 400, "Size must be a positive integer")]
fn what_cannot_be_is_refused(#[case] more: Value, #[case] status: u16, #[case] reason: &str) {
    let refusal = top(&more, None).expect_err("a refusal");
    assert_eq!((refusal.status, refusal.reason.as_str()), (status, reason));
    let is_invalid = refusal.kind == "action_request_validation_exception";
    assert_eq!(is_invalid, reason.starts_with("Validation Failed"));
}

#[test]
fn a_forecaster_without_categories_has_no_entities() {
    let wanted = Wanted::parse(&body(&json!({}))).expect("a body");
    let refusal = TopForecasts::new(wanted, ("f1", &forecaster(&json!([]))), None);
    assert_eq!(
        refusal.expect_err("a refusal").reason,
        "No category fields found for forecaster ID f1"
    );
}

#[test]
fn buckets_show_their_entities_and_numbers() {
    const NAME: &str = "MAX_VALUE_WITHIN_THE_HORIZON";
    let entity = json!([{"name": "host", "value": "a"}, {"name": "port", "value": "1"}]);
    let bucket = json!({
        "key": "1", "doc_count": 24, NAME: {"value": 88.5},
        "_one": {"hits": {"hits": [{"_source": {"entity": entity}}]}}
    });
    let answer = |buckets: Value| json!({"aggregations": {"term_agg": {"buckets": buckets}}});
    let whole = top(&json!({}), None).expect("a search");
    let shown = whole.buckets(&answer(json!([bucket])));
    assert_eq!(
        shown,
        Ok(vec![json!({
            "key": {"host": "a", "port": "1"}, "doc_count": 24, "bucket_index": 0, NAME: 88.5
        })])
    );
    let part = top(&json!({"split_by": "port"}), None).expect("a search");
    let shown = part.buckets(&answer(json!([bucket]))).expect("buckets");
    assert_eq!(shown[0]["key"], json!({"port": "1"}));
    assert_eq!(
        whole.buckets(&json!({})),
        Ok(Vec::new()),
        "there is no index yet"
    );
    let none = whole.buckets(&answer(json!([]))).expect_err("a refusal");
    assert_eq!(
        (none.status, none.kind),
        (404, "resource_not_found_exception")
    );
    let many = json!({"key": "1", "doc_count": 1, NAME: {"values": {}}});
    let refusal = whole
        .buckets(&answer(json!([many])))
        .expect_err("a refusal");
    assert_eq!(refusal.reason, "Failed to find valid aggregation result");
}
