use edgewit_datasource::answer::{Metric, Series};
use rstest::rstest;
use serde_json::{Map, Value, json};

use super::{Asked, ask, described, exemplars, listed, mappings, ranges, sources};
use crate::{
    mapping::Mappings,
    ppl::{jdbc, parser::parse, table::Table},
    sql::SqlError,
};

/// 2024-01-01 00:00:00.
const YEAR: i64 = 1_704_067_200;

fn metric() -> Mappings {
    mappings(&["instance".to_owned(), "job".to_owned()])
}

fn asked(commands: &str) -> Result<Asked, SqlError> {
    let query = parse(&format!("source = prom.pump_pressure{commands}")).unwrap();
    ask(query, "pump_pressure", &metric())
}

fn series(labels: &[(&str, &str)], values: &[(i64, f64)]) -> Series {
    let labels = labels.iter();
    Series {
        labels: labels
            .map(|(name, value)| ((*name).to_owned(), Value::from(*value)))
            .collect(),
        values: values
            .iter()
            .map(|(at, value)| (*at, json!(value)))
            .collect(),
    }
}

/// The names and the rows of `table`.
fn shown(table: &Table) -> Value {
    let answer = jdbc(&table.columns, &table.rows());
    let schema = answer["schema"].as_array().into_iter().flatten();
    let schema: Map<String, Value> = schema
        .map(|column| {
            let name = column["name"].as_str().unwrap_or_default();
            (name.to_owned(), column["type"].clone())
        })
        .collect();
    let names = table.columns.iter().map(|column| column.name.clone());
    json!([names.collect::<Vec<_>>(), schema, answer["datarows"]])
}

/// What OpenSearch 3.10 asks a server for the same queries.
#[rstest]
#[case::the_last_hour("", "pump_pressure", (YEAR - 3600, YEAR), "14s")]
#[case::between(
    " | where @timestamp > '2024-01-01 00:00:00' and @timestamp < '2024-01-01 01:00:00'",
    "pump_pressure{}",
    (YEAR, YEAR + 3600),
    "14s"
)]
#[case::after(" | where @timestamp > '2023-01-01 00:00:00'", "pump_pressure{}", (1_672_531_200, 1_672_534_800), "14s")]
#[case::before_with_a_label(
    " | where @timestamp <= '2024-01-01 00:00:00' and job = 'north'",
    r#"pump_pressure{job="north"}"#,
    (YEAR - 3600, YEAR),
    "14s"
)]
#[case::the_time_on_the_right(
    " | where '2024-01-01 01:00:00' >= @timestamp and 'north' = job",
    r#"pump_pressure{job="north"}"#,
    (YEAR, YEAR + 3600),
    "14s"
)]
#[case::several_conditions(
    " | where job = 'north' | where instance = 'a:1' | where @timestamp >= '2024-01-01 00:00:00'",
    r#"pump_pressure{job="north" , instance="a:1"}"#,
    (YEAR, YEAR + 3600),
    "14s"
)]
#[case::the_narrowest(
    " | where @timestamp > '2024-01-01 00:00:00' and @timestamp > '2024-01-01 00:30:00' \
     and @timestamp < '2024-01-01 01:00:00' and @timestamp < '2024-01-02 00:00:00'",
    "pump_pressure{}",
    (YEAR + 1800, YEAR + 3600),
    "7s"
)]
#[case::a_quote(
    r#" | where job = 'a"} or up{b="'"#,
    r#"pump_pressure{job="a\"} or up{b=\""}"#,
    (YEAR - 3600, YEAR),
    "14s"
)]
#[case::averages(
    " | stats avg(@value) by span(@timestamp, 1m), job",
    "avg by(job) (avg_over_time(pump_pressure[1m]))",
    (YEAR - 3600, YEAR),
    "1m"
)]
#[case::named(
    " | where job = 'north' | stats max(@value) as m by instance, job, span(@timestamp, 30s) as t",
    r#"max by(instance, job) (max_over_time(pump_pressure{job="north"}[30s]))"#,
    (YEAR - 3600, YEAR),
    "30s"
)]
#[case::how_many(
    " | stats count() by span(@timestamp, 1h)",
    "count  (count_over_time(pump_pressure[1h]))",
    (YEAR - 3600, YEAR),
    "1h"
)]
#[case::a_chart(
    " | timechart span=1m max(@value) by job",
    "max by(job) (max_over_time(pump_pressure{}[1m]))",
    (YEAR - 3600, YEAR),
    "1m"
)]
fn conditions_and_groups_become_a_query(
    #[case] commands: &str,
    #[case] query: &str,
    #[case] ends: (i64, i64),
    #[case] step: &str,
) {
    let range = asked(commands).unwrap().range(YEAR);

    assert_eq!(
        (
            range.query.as_str(),
            (range.start, range.end),
            range.step.as_str()
        ),
        (query, ends, step)
    );
}

#[rstest]
#[case::another_time(
    " | where @timestamp = '2024-01-01 00:00:00'",
    "Prometheus Datasource doesn't support = of @timestamp in where command."
)]
#[case::one_time_or_another(
    " | where @timestamp < '2024-01-01' or job = 'a'",
    "Prometheus Datasource doesn't support or of @timestamp in where command."
)]
#[case::groups_of_some(
    " | where job != 'north' | stats avg(@value) by span(@timestamp, 1m)",
    "Prometheus Datasource doesn't support != in where command."
)]
#[case::groups_of_either(
    " | where job = 'a' or job = 'b' | stats avg(@value) by span(@timestamp, 1m)",
    "Prometheus Datasource doesn't support or in where command."
)]
#[case::groups_by_value(
    " | where @value > 2 | stats avg(@value) by span(@timestamp, 1m)",
    "Prometheus Datasource doesn't support > in where command."
)]
#[case::groups_with_a_label(
    " | where isnotnull(job) | stats avg(@value) by span(@timestamp, 1m)",
    "Prometheus Datasource doesn't support isnotnull in where command."
)]
#[case::words(
    " job = 'north'",
    "Prometheus Datasource doesn't support query_string in where command."
)]
#[case::no_span(
    " | stats avg(@value) by job",
    "Prometheus Catalog doesn't support aggregations without span expression"
)]
#[case::two(
    " | stats avg(@value), max(@value) by span(@timestamp, 1m)",
    "Prometheus Catalog doesn't multiple aggregations in stats command"
)]
#[case::another_function(
    " | stats stddev_pop(@value) by span(@timestamp, 1m)",
    "Prometheus Catalog only supports [count, min, max, avg, sum] aggregations."
)]
#[case::different_ones(
    " | stats distinct_count(@value) by span(@timestamp, 1m)",
    "Prometheus Catalog only supports [count, min, max, avg, sum] aggregations."
)]
#[case::of_a_label(
    " | stats max(job) by span(@timestamp, 1m)",
    "Prometheus Catalog only aggregates the field [@value]"
)]
#[case::of_twice(
    " | stats max(@value * 2) by span(@timestamp, 1m)",
    "Prometheus Catalog only aggregates the field [@value]"
)]
#[case::all_of_nothing(" | stats sum() by span(@timestamp, 1m)", "")]
#[case::months(
    " | stats max(@value) by span(@timestamp, 1M)",
    "Prometheus Catalog only supports spans of seconds, minutes, hours, days, weeks and years"
)]
fn what_prometheus_does_not_do_is_refused(#[case] commands: &str, #[case] expected: &str) {
    let query = parse(&format!("source = prom.pump_pressure{commands}"));
    let refused = query.and_then(|query| ask(query, "pump_pressure", &metric()));
    let error = refused.unwrap_err();

    assert_eq!(error.status, 400, "{error:?}");
    if !expected.is_empty() {
        assert_eq!(error.details, expected);
    }
}

#[rstest]
#[case::in_a_condition(" | where nope = 'x'")]
#[case::in_groups(" | stats avg(@value) by span(@timestamp, 1m), nope")]
fn a_label_that_no_series_has_is_not_found(#[case] commands: &str) {
    let error = asked(commands).unwrap_err();

    assert!(error.details.contains("nope"), "{error:?}");
    assert_eq!(error.status, 400);
}

#[test]
fn each_value_is_a_row() {
    let asked = asked("").unwrap();
    let found = vec![
        series(
            &[
                ("__name__", "pump_pressure"),
                ("instance", "a:1"),
                ("job", "north"),
            ],
            &[(YEAR * 1000, 1.0), (YEAR * 1000 + 15_500, 2.5)],
        ),
        series(&[("instance", "b:1")], &[(YEAR * 1000, 7.0)]),
    ];

    assert_eq!(
        shown(&asked.table(&metric(), &found)),
        json!([
            ["instance", "@timestamp", "@value", "job"],
            {"instance": "string", "@timestamp": "timestamp", "@value": "double", "job": "string"},
            [
                ["a:1", "2024-01-01 00:00:00", 1.0, "north"],
                ["a:1", "2024-01-01 00:00:15.5", 2.5, "north"],
                ["b:1", "2024-01-01 00:00:00", 7.0, null]
            ]
        ])
    );
}

#[rstest]
#[case::averages(
    "avg(@value) by span(@timestamp, 1m), job",
    json!([
        ["avg(@value)", "span(@timestamp,1m)", "job"],
        {"avg(@value)": "double", "span(@timestamp,1m)": "timestamp", "job": "string"},
        [[1.5, "2024-01-01 00:00:00", "north"], [2.0, "2024-01-01 00:01:00", "north"]]
    ])
)]
#[case::the_span_comes_first(
    "max(@value) as m by job, span(@timestamp, 30s) as t",
    json!([
        ["m", "t", "job"],
        {"m": "double", "t": "timestamp", "job": "string"},
        [[1.5, "2024-01-01 00:00:00", "north"], [2.0, "2024-01-01 00:01:00", "north"]]
    ])
)]
#[case::whole_numbers(
    "count() as c by span(@timestamp, 1m) as t",
    json!([
        ["c", "t"],
        {"c": "bigint", "t": "timestamp"},
        [[2, "2024-01-01 00:00:00"], [2, "2024-01-01 00:01:00"]]
    ])
)]
fn groups_have_the_columns_of_stats(#[case] stats: &str, #[case] expected: Value) {
    let asked = asked(&format!(" | stats {stats}")).unwrap();
    let values = [(YEAR * 1000, 1.5), (YEAR * 1000 + 60_000, 2.0)];

    let table = asked.table(&metric(), &[series(&[("job", "north")], &values)]);

    assert_eq!(shown(&table), expected);
}

#[test]
fn the_commands_after_them_are_left() {
    let left = |commands: &str| asked(commands).unwrap().rest;
    let of = |commands: &str| parse(&format!("source = x{commands}")).unwrap().commands;

    assert_eq!(left(" | where job = 'a' | head 2"), of(" | head 2"));
    assert_eq!(
        left(" | where job = 'a' and @value > 2 | where job != 'b'"),
        of(" | where @value > 2 | where job != 'b'")
    );
    assert_eq!(
        left(" | stats max(@value) as m by span(@timestamp, 1m) | where m > 2"),
        of(" | where m > 2")
    );
    assert_eq!(
        left(" | head 2 | where job = 'a'"),
        of(" | head 2 | where job = 'a'")
    );
}

#[test]
fn metrics_and_their_fields_are_listed() {
    let metric_of = |name: &str| Metric {
        name: name.to_owned(),
        kind: "gauge".to_owned(),
        unit: "bar".to_owned(),
        help: "Pressure in bar".to_owned(),
    };
    let names = |table: &Table| shown(table)[0].clone();

    let found = listed("prom", vec![metric_of("pump_pressure")]);
    assert_eq!(
        names(&found),
        json!([
            "TABLE_CATALOG",
            "TABLE_SCHEMA",
            "TABLE_NAME",
            "TABLE_TYPE",
            "UNIT",
            "REMARKS"
        ])
    );
    assert_eq!(
        found.rows(),
        [[
            "prom",
            "default",
            "pump_pressure",
            "gauge",
            "bar",
            "Pressure in bar"
        ]
        .map(Value::from)]
    );

    let found = described(("prom", "default"), "pump_pressure", &metric());
    assert_eq!(
        names(&found),
        json!([
            "TABLE_CATALOG",
            "TABLE_SCHEMA",
            "TABLE_NAME",
            "COLUMN_NAME",
            "DATA_TYPE"
        ])
    );
    let fields = [
        ("instance", "string"),
        ("@timestamp", "timestamp"),
        ("@value", "double"),
        ("job", "string"),
    ];
    assert_eq!(
        found.rows(),
        fields
            .map(|(name, kind)| ["prom", "default", "pump_pressure", name, kind].map(Value::from))
    );

    let found = sources(&["prom".to_owned()]);
    assert_eq!(names(&found), json!(["DATASOURCE_NAME", "CONNECTOR_TYPE"]));
    assert_eq!(found.rows(), [["prom", "PROMETHEUS"].map(Value::from)]);
}

#[test]
fn a_range_has_one_row_for_each_series() {
    let found = vec![series(
        &[("job", "north")],
        &[(YEAR * 1000, 1.0), (YEAR * 1000 + 15_500, 2.5)],
    )];

    assert_eq!(
        shown(&ranges(found)),
        json!([
            ["@labels", "@timestamp", "@value"],
            {"@labels": "struct", "@timestamp": "array", "@value": "array"},
            [[{"job": "north"}, ["2024-01-01 00:00:00", "2024-01-01 00:00:15.5"], [1.0, 2.5]]]
        ])
    );
}

#[test]
fn exemplars_have_one_row_for_each_series() {
    let found = vec![(json!({"job": "north"}), json!([{"value": 6.0}]))];

    assert_eq!(
        shown(&exemplars(found)),
        json!([
            ["seriesLabels", "exemplars"],
            {"seriesLabels": "struct", "exemplars": "array"},
            [[{"job": "north"}, [{"value": 6.0}]]]
        ])
    );
}
