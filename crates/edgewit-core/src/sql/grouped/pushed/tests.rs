use rstest::rstest;
use serde_json::{Value, json};

use super::{PAGE, Pushed};
use crate::sql::{
    SqlError,
    expression::{Context, Dialect},
    filter::filter,
    grouped::{Grouping, Groups, tests::mappings},
    parser::{Select, select_of},
};

fn context() -> Context {
    Context::new(Dialect::Sql)
}

fn grouping(select: &Select) -> Grouping {
    Grouping::of_index(select, &mappings(), Dialect::Sql)
        .unwrap_or_else(|error| panic!("{error:?}"))
}

fn pushed(sql: &str) -> Result<Option<Pushed>, SqlError> {
    let (select, mappings) = (select_of(sql), mappings());
    let filter = filter(select.filter.as_ref(), &mappings, &context())?;
    Pushed::new(&grouping(&select), &filter, (&mappings, &context()))
}

/// The search of the first pass of `sql`.
fn body(sql: &str, after: Option<&Value>) -> Value {
    let pushed = pushed(sql)
        .unwrap_or_default()
        .unwrap_or_else(|| panic!("{sql}"));
    pushed.body(&pushed.passes()[0], after)
}

/// The rows of `sql` when its passes are answered with `answers`.
fn rows(sql: &str, answers: &[Value]) -> Vec<Value> {
    let grouping = grouping(&select_of(sql));
    let pushed = pushed(sql)
        .unwrap_or_default()
        .unwrap_or_else(|| panic!("{sql}"));
    let mut groups = Groups::default();
    for (missing, answer) in pushed.passes().iter().zip(answers) {
        let next = pushed.add(&grouping, &mut groups, &context(), (missing, answer));
        assert_eq!(next, Ok(None));
    }
    let rows = grouping.rows(groups, &context()).unwrap_or_default();
    rows.into_iter().map(Value::from).collect()
}

#[test]
fn a_group_by_becomes_a_composite_of_terms_with_its_metrics() {
    let found = body(
        "SELECT t, count(*), count(DISTINCT k), max(n), avg(n), stddev(n), percentile(n, 90) FROM a WHERE n > 1 \
         GROUP BY t",
        Some(&json!({"g0": "x"})),
    );

    assert_eq!(
        found,
        json!({"size": 0, "query": {"range": {"n": {"gt": 1}}}, "aggs": {"groups": {
            "composite": {
                "size": PAGE,
                "sources": [{"g0": {"terms": {"field": "t.raw"}}}],
                "after": {"g0": "x"},
            },
            "aggs": {
                "a1": {"cardinality": {"field": "k"}},
                "a2": {"max": {"field": "n"}},
                "a3": {"stats": {"field": "n"}},
                "a4": {"extended_stats": {"field": "n"}},
                "a5": {"percentiles": {"field": "n", "percents": [90.0]}},
            },
        }}})
    );
}

#[test]
fn aggregates_without_group_by_count_every_hit() {
    let sql =
        "SELECT count(*), avg(n), count(k) FILTER(WHERE b), count(*) FILTER(WHERE n > 1) FROM a";

    assert_eq!(
        body(sql, None),
        json!({"size": 0, "track_total_hits": true, "query": {"match_all": {}}, "aggs": {
            "a1": {"stats": {"field": "n"}},
            "a2": {"filter": {"term": {"b": true}}, "aggs": {"of": {"value_count": {"field": "k"}}}},
            "a3": {"filter": {"range": {"n": {"gt": 1}}}},
        }})
    );
    let answer = json!({"hits": {"total": {"value": 4}}, "aggregations": {
        "a1": {"count": 2, "sum": 5.0}, "a2": {"doc_count": 3, "of": {"value": 2}}, "a3": {"doc_count": 1},
    }});
    assert_eq!(rows(sql, &[answer]), [json!([4, 2.5, 2, 1])]);
}

#[rstest]
#[case::text("upper(k)", json!({"terms": {"field": "k"}}))]
#[case::a_flag("not b", json!({"terms": {"field": "b"}}))]
#[case::a_text_with_a_keyword("length(t)", json!({"terms": {"field": "t.raw"}}))]
#[case::a_day("year(ts)", json!({"date_histogram": {"field": "ts", "fixed_interval": "1d"}}))]
#[case::an_hour("hour(ts)", json!({"date_histogram": {"field": "ts", "fixed_interval": "1h"}}))]
#[case::a_minute("minute(ts)", json!({"date_histogram": {"field": "ts", "fixed_interval": "1m"}}))]
#[case::a_second("second(ts)", json!({"date_histogram": {"field": "ts", "fixed_interval": "1s"}}))]
fn an_expression_groups_by_what_it_reads(#[case] group: &str, #[case] source: Value) {
    let found = body(&format!("SELECT count(*) FROM a GROUP BY {group}"), None);

    let sources = &found["aggs"]["groups"]["composite"]["sources"];
    assert_eq!(*sources, json!([{"g0": source}]));
}

#[rstest]
#[case::a_number_that_is_computed("SELECT count(*) FROM a GROUP BY n % 2")]
#[case::a_time_to_the_fraction("SELECT count(*) FROM a GROUP BY time(ts)")]
#[case::a_condition("SELECT k, count(*) FROM a WHERE abs(n) > 1 GROUP BY k")]
#[case::an_aggregate_of_an_expression("SELECT max(n + 1) FROM a")]
#[case::some_rows_by_an_expression("SELECT count(*) FILTER(WHERE abs(n) > 1) FROM a")]
#[case::a_count_that_does_not_add_up("SELECT count(DISTINCT n) FROM a GROUP BY upper(k)")]
#[case::a_percentile_that_does_not_add_up("SELECT percentile(n, 50) FROM a GROUP BY upper(k)")]
#[case::too_many_fields("SELECT count(*) FROM a GROUP BY k, n, f, b, ts")]
fn what_a_search_cannot_count_is_left_to_the_hits(#[case] sql: &str) {
    assert!(matches!(pushed(sql), Ok(None)));
}

#[test]
fn each_pass_searches_the_groups_missing_some_values() {
    let found = pushed("SELECT k, n, count(*) FROM a GROUP BY k, n, upper(k)")
        .unwrap_or_default()
        .unwrap_or_else(|| panic!("pushed"));

    // `k` is read once for the two keys.
    assert_eq!(
        found.passes(),
        [[false, false], [true, false], [false, true], [true, true]]
    );
    assert_eq!(
        found.body(&[false, true], None),
        json!({"size": 0, "query": {"bool": {"filter": [{"match_all": {}}], "must_not": [{"exists": {"field": "n"}}]}},
            "aggs": {"groups": {"composite": {"size": PAGE, "sources": [{"g0": {"terms": {"field": "k"}}}]}, "aggs": {}}}})
    );
}

#[test]
fn buckets_with_the_same_keys_become_one_group() {
    let sql = "SELECT year(ts), count(*), sum(n), max(n) FROM a GROUP BY year(ts)";
    let day = |millis: i64, count: u64, sum: f64, max: f64| json!({"key": {"g0": millis}, "doc_count": count, "a1": {"count": count, "sum": sum}, "a2": {"value": max}});
    let found = json!({"aggregations": {"groups": {"buckets": [
        day(1_704_067_200_000, 2, 5.0, 4.0), day(1_706_659_200_000, 1, 7.0, 7.0), day(915_148_800_000, 1, 1.0, 1.0),
    ]}}});
    let missing = json!({"hits": {"total": {"value": 1}}, "aggregations": {
        "a1": {"count": 0, "sum": 0.0}, "a2": {"value": null},
    }});

    assert_eq!(
        rows(sql, &[found, missing]),
        [
            json!([null, 1, 0, null]),
            json!([1999, 1, 1, 1]),
            json!([2024, 3, 12, 7])
        ]
    );
}

#[test]
fn a_pass_of_only_missing_values_shows_a_group_only_when_it_has_rows() {
    let sql = "SELECT k, count(*) FROM a GROUP BY k";
    let none = json!({"aggregations": {"groups": {"buckets": []}}});
    let missing = |count: u64| json!({"hits": {"total": {"value": count}}, "aggregations": {}});

    assert_eq!(rows(sql, &[none.clone(), missing(0)]), [json!(null); 0]);
    assert_eq!(rows(sql, &[none, missing(2)]), [json!([null, 2])]);
}

#[rstest]
#[case::a_flag("b", json!(1), json!(true))]
#[case::a_time("ts", json!(1_706_832_000_000_i64), json!("2024-02-02 00:00:00"))]
#[case::a_whole_number("n", json!(7.0), json!(7))]
#[case::a_fraction("f", json!(7.0), json!(7.0))]
fn keys_show_in_the_type_of_their_field(
    #[case] field: &str,
    #[case] key: Value,
    #[case] expected: Value,
) {
    let sql = format!("SELECT {field} FROM a GROUP BY {field}");
    let bucket = json!({"key": {"g0": key}, "doc_count": 1});

    let found = rows(
        &sql,
        &[json!({"aggregations": {"groups": {"buckets": [bucket]}}})],
    );

    assert_eq!(found, [json!([expected])]);
}

#[rstest]
#[case::a_full_page(PAGE, Some(json!({"g0": "z"})))]
#[case::the_last_page(PAGE - 1, None)]
fn a_full_page_asks_for_the_next(#[case] count: u64, #[case] expected: Option<Value>) {
    let sql = "SELECT k FROM a GROUP BY k";
    let buckets: Vec<Value> = (0..count)
        .map(|number| json!({"key": {"g0": number.to_string()}, "doc_count": 1}))
        .collect();
    let answer =
        json!({"aggregations": {"groups": {"buckets": buckets, "after_key": {"g0": "z"}}}});
    let pushed = pushed(sql)
        .unwrap_or_default()
        .unwrap_or_else(|| panic!("pushed"));

    let next = pushed.add(
        &grouping(&select_of(sql)),
        &mut Groups::default(),
        &context(),
        (&[false], &answer),
    );

    assert_eq!(next, Ok(expected));
}
