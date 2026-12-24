use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::search::request;

fn mappings(l: &str) -> Mappings {
    Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"},
        "l": {"type": l},
        "b": {"type": "boolean"},
        "at": {"type": "date"},
        "ip": {"type": "ip"},
        "u": {"type": "unsigned_long"},
        "f": {"type": "half_float"},
    }}))
    .unwrap()
}

fn request(body: &Value) -> SearchRequest {
    let node = request::body(body.to_string().as_bytes()).unwrap();
    let mut request = request::search(node.as_ref(), None, None).unwrap();
    request.names = Names::Typed;
    request
}

/// The aggregations `answer` with the names of those in `aggs`, on indices with `all` mappings.
fn named(aggs: &Value, answer: &Value, all: &[Mappings]) -> Value {
    let mut body = json!({ "aggregations": answer });
    name_in(&mut body, &request(&json!({ "aggs": aggs })), &all.iter());
    body["aggregations"].take()
}

/// The names of OpenSearch 3.10's results.
#[rstest]
#[case::terms_of_text(json!({"terms": {"field": "k"}}), "sterms")]
#[case::terms_of_ips(json!({"terms": {"field": "ip"}}), "sterms")]
#[case::terms_of_whole_numbers(json!({"terms": {"field": "l"}}), "lterms")]
#[case::terms_of_booleans(json!({"terms": {"field": "b"}}), "lterms")]
#[case::terms_of_dates(json!({"terms": {"field": "at"}}), "lterms")]
#[case::terms_of_unsigned(json!({"terms": {"field": "u"}}), "ulterms")]
#[case::terms_of_fractions(json!({"terms": {"field": "f"}}), "dterms")]
#[case::terms_of_nothing(json!({"terms": {"field": "none"}}), "sterms")]
#[case::rare_text(json!({"rare_terms": {"field": "k"}}), "srareterms")]
#[case::rare_numbers(json!({"rare_terms": {"field": "l"}}), "lrareterms")]
#[case::rare_nothing(json!({"rare_terms": {"field": "none"}}), "sterms")]
#[case::significant_text(json!({"significant_terms": {"field": "k"}}), "sigsterms")]
#[case::significant_numbers(json!({"significant_terms": {"field": "l"}}), "siglterms")]
#[case::significant_nothing(json!({"significant_terms": {"field": "none"}}), "sigsterms")]
#[case::percentiles(json!({"percentiles": {"field": "l"}}), "tdigest_percentiles")]
#[case::ranks(json!({"percentile_ranks": {"field": "l", "values": [1]}}), "tdigest_percentile_ranks")]
#[case::diversified(json!({"diversified_sampler": {"field": "k"}, "aggs": {"m": {"max": {"field": "l"}}}}), "sampler")]
#[case::a_metric(json!({"max": {"field": "l"}}), "max")]
#[case::dates(json!({"date_histogram": {"field": "at", "fixed_interval": "1d"}}), "date_histogram")]
fn a_result_has_its_type_in_its_name(#[case] agg: Value, #[case] kind: &str) {
    let shown = named(&json!({ "a": agg }), &json!({"a": {}}), &[mappings("long")]);
    assert_eq!(shown, json!({ format!("{kind}#a"): {} }));
}

#[rstest]
#[case::sum("sum_bucket", "simple_value")]
#[case::max("max_bucket", "bucket_metric_value")]
#[case::min("min_bucket", "bucket_metric_value")]
#[case::stats("stats_bucket", "stats_bucket")]
#[case::extended("extended_stats_bucket", "extended_stats_bucket")]
#[case::percentiles("percentiles_bucket", "percentiles_bucket")]
fn a_result_of_other_results_has_its_type_too(#[case] pipeline: &str, #[case] kind: &str) {
    let aggs = json!({
        "h": {"histogram": {"field": "l", "interval": 1}, "aggs": {
            "m": {"max": {"field": "l"}},
            "d": {"derivative": {"buckets_path": "m"}},
        }},
        "p": {pipeline: {"buckets_path": "h>m"}},
    });
    let answer = json!({"h": {"buckets": [{"m": 1, "d": 2}]}, "p": {}});
    assert_eq!(
        named(&aggs, &answer, &[mappings("long")]),
        json!({
            "histogram#h": {"buckets": [{"max#m": 1, "derivative#d": 2}]},
            format!("{kind}#p"): {},
        })
    );
}

#[rstest]
#[case::keyed(json!({"filters": {"filters": {"x": {"match_all": {}}}}}), json!({"buckets": {"x": {"m": 1}}}), json!({"filters#a": {"buckets": {"x": {"max#m": 1}}}}))]
#[case::single(json!({"global": {}}), json!({"m": 1}), json!({"global#a": {"max#m": 1}}))]
#[case::composite(json!({"composite": {"sources": [{"k": {"terms": {"field": "k"}}}, {"l": {"terms": {"field": "l"}}}]}}), json!({"buckets": [{"m": 1}]}), json!({"composite#a": {"buckets": [{"max#m": 1}]}}))]
#[case::several(json!({"multi_terms": {"terms": [{"field": "k"}, {"field": "l"}]}}), json!({"buckets": [{"m": 1}]}), json!({"multi_terms#a": {"buckets": [{"max#m": 1}]}}))]
fn the_names_inside_a_bucket_have_types(
    #[case] mut agg: Value,
    #[case] answer: Value,
    #[case] expected: Value,
) {
    agg["aggs"] = json!({"m": {"max": {"field": "l"}}});
    assert_eq!(
        named(
            &json!({ "a": agg }),
            &json!({ "a": answer }),
            &[mappings("long")]
        ),
        expected
    );
}

#[test]
fn whole_numbers_among_fractions_are_fractions() {
    let aggs = json!({"a": {"terms": {"field": "l"}}});
    let all = [mappings("double"), mappings("long")];
    assert_eq!(
        named(&aggs, &json!({"a": {}}), &all),
        json!({"dterms#a": {}})
    );
}

#[test]
fn suggestions_have_their_types() {
    let asked = json!({"suggest": {
        "a": {"text": "x", "term": {"field": "t"}},
        "b": {"text": "x", "phrase": {"field": "t"}},
        "c": {"prefix": "x", "completion": {"field": "s"}},
    }});
    let mut body = json!({"suggest": {"a": [], "b": [], "c": []}});
    name_in(&mut body, &request(&asked), &std::iter::empty());
    assert_eq!(
        body,
        json!({"suggest": {"term#a": [], "phrase#b": [], "completion#c": []}})
    );
}

#[test]
fn a_search_that_does_not_ask_keeps_its_names() {
    let mut asked = request(&json!({"aggs": {"a": {"max": {"field": "l"}}}}));
    asked.names = Names::Plain;
    let mut body = json!({"aggregations": {"a": {"value": 1}}});
    name_in(&mut body, &asked, &std::iter::empty());
    assert_eq!(body, json!({"aggregations": {"a": {"value": 1}}}));
}
