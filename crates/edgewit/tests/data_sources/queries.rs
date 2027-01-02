//! PPL over the metrics of a data source.

use edgewit_core::search::now;
use rstest::rstest;
use serde_json::{Value, json};

use super::{App, SOURCES};

const PPL: &str = "POST /_plugins/_ppl";

/// The hour that most queries are about.
const HOUR: &str =
    "where @timestamp > '2024-01-01 00:00:00' and @timestamp < '2024-01-01 01:00:00'";

fn asking(query: &str) -> Value {
    json!({"query": query.replace("HOUR", HOUR)})
}

impl App {
    /// The names of the columns and the rows that `query` answers.
    async fn rows(&self, query: &str) -> (String, Value) {
        let answer = self.ok(PPL, Some(asking(query))).await;
        let columns = answer["schema"].as_array().into_iter().flatten();
        let names = columns.map(|column| column["name"].as_str().unwrap_or_default());
        (
            names.collect::<Vec<_>>().join(" "),
            answer["datarows"].clone(),
        )
    }

    /// The queries of ranges that the server got, with their times.
    fn ranges(&self) -> Vec<Vec<(String, String)>> {
        let heard = self.heard();
        let ranges = heard
            .iter()
            .filter(|heard| heard.uri.path() == "/api/v1/query_range");
        let pairs = |query: &str| {
            let pairs = url::form_urlencoded::parse(query.as_bytes());
            pairs.into_owned().collect::<Vec<_>>()
        };
        ranges
            .map(|heard| pairs(heard.uri.query().unwrap_or_default()))
            .collect()
    }
}

fn range(query: &str, start: i64, end: i64, step: &str) -> Vec<(String, String)> {
    let (start, end) = (start.to_string(), end.to_string());
    [
        ("query", query),
        ("start", &start),
        ("end", &end),
        ("step", step),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .to_vec()
}

const YEAR: i64 = super::YEAR;

#[rstest]
#[case::all(
    "source = prom.pump_pressure | HOUR",
    "instance @timestamp @value job",
    json!([
        ["a:1", "2024-01-01 00:00:00", 1.0, "north"],
        ["a:1", "2024-01-01 00:00:15.5", 2.5, "north"],
        ["b:1", "2024-01-01 00:00:00", 7.0, "south"]
    ]),
    "pump_pressure{}",
    "14s"
)]
#[case::of_the_schema(
    "source = prom.default.`pump_pressure` | HOUR and job = 'north' | sort - @value | head 1 | fields job, @value",
    "job @value",
    json!([["south", 7.0]]),
    r#"pump_pressure{job="north"}"#,
    "14s"
)]
#[case::what_prometheus_cannot_say(
    "source = prom.pump_pressure | HOUR and @value > 2 | where job != 'south' | fields instance, @value",
    "instance @value",
    json!([["a:1", 2.5]]),
    "pump_pressure{}",
    "14s"
)]
#[case::computed(
    "source = prom.pump_pressure as p | HOUR | eval twice = p.@value * 2 | stats sum(twice) as s by p.job",
    "s p.job",
    json!([[7.0, "north"], [14.0, "south"]]),
    "pump_pressure{}",
    "14s"
)]
#[case::in_groups(
    "source = prom.pump_pressure | HOUR | stats avg(@value) as a by span(@timestamp, 1m) as t, job | where job = 'north'",
    "a t job",
    json!([[1.5, "2024-01-01 00:00:00", "north"], [2.0, "2024-01-01 00:01:00", "north"]]),
    "avg by(job) (avg_over_time(pump_pressure{}[1m]))",
    "1m"
)]
#[case::no_number(
    "source = prom.pump_pressure | HOUR | stats max(@value) by span(@timestamp, 1m), job | where isnull(`max(@value)`) | fields job",
    "job",
    json!([["south"]]),
    "max by(job) (max_over_time(pump_pressure{}[1m]))",
    "1m"
)]
#[case::over_time(
    "source = prom.pump_pressure | HOUR | timechart span=1m avg(@value) by job",
    "@timestamp job avg(@value)",
    json!([
        ["2024-01-01 00:00:00", "north", 1.5],
        ["2024-01-01 00:00:00", "south", null],
        ["2024-01-01 00:01:00", "north", 2.0]
    ]),
    "avg by(job) (avg_over_time(pump_pressure{}[1m]))",
    "1m"
)]
#[tokio::test]
async fn a_metric_is_read_like_an_index(
    #[case] query: &str,
    #[case] columns: &str,
    #[case] rows: Value,
    #[case] asked: &str,
    #[case] step: &str,
) {
    let app = App::start().await;

    assert_eq!(app.rows(query).await, (columns.to_owned(), rows));
    assert_eq!(app.ranges(), [range(asked, YEAR, YEAR + 3600, step)]);
}

#[tokio::test]
async fn without_a_time_the_last_hour_is_read() {
    let app = App::start().await;
    let before = now() / 1000;
    app.rows("source = prom.pump_pressure").await;
    let after = now() / 1000;

    let asked = app.ranges().remove(0);
    let end: i64 = asked[2].1.parse().expect("seconds");
    assert!((before..=after).contains(&end), "{asked:?}");
    assert_eq!(asked, range("pump_pressure", end - 3600, end, "14s"));
}

#[rstest]
#[case::a_range(
    "source = prom.query_range('pump_pressure{job=\"north\"}', 1704067200, 1704070800, '14s') | head 1",
    "@labels @timestamp @value",
    json!([[
        {"__name__": "pump_pressure", "instance": "a:1", "job": "north"},
        ["2024-01-01 00:00:00", "2024-01-01 00:00:15.5"],
        [1.0, 2.5]
    ]])
)]
#[case::exemplars(
    "source = prom.query_exemplars(query='pump_pressure', starttime=1, endtime=2)",
    "seriesLabels exemplars",
    json!([[
        {"__name__": "pump_pressure", "instance": "a:1", "job": "north"},
        [{"labels": {"traceID": "t1"}, "timestamp": "2020-09-14 15:22:25.479", "value": 6.0}]
    ]])
)]
#[case::the_metrics(
    "source = prom.information_schema.tables | fields TABLE_NAME, TABLE_TYPE, UNIT, REMARKS",
    "TABLE_NAME TABLE_TYPE UNIT REMARKS",
    json!([["pump_pressure", "gauge", "bar", "Pressure in bar"]])
)]
#[case::its_fields(
    "describe prom.pump_pressure | fields COLUMN_NAME, DATA_TYPE",
    "COLUMN_NAME DATA_TYPE",
    json!([["instance", "string"], ["@timestamp", "timestamp"], ["@value", "double"], ["job", "string"]])
)]
#[case::the_sources(
    "show datasources",
    "DATASOURCE_NAME CONNECTOR_TYPE",
    json!([["prom", "PROMETHEUS"]])
)]
#[tokio::test]
async fn a_source_has_functions_and_lists(
    #[case] query: &str,
    #[case] columns: &str,
    #[case] rows: Value,
) {
    let app = App::start().await;

    assert_eq!(app.rows(query).await, (columns.to_owned(), rows));
}

/// An index and a metric in one query, either of which can be around the other.
#[rstest]
#[case::beside(
    "source = pumps | join on pumps.site = p.job [source = prom.pump_pressure as p | HOUR | fields job, @value] \
     | fields name, @value | sort @value",
    json!([["P1", 1.0], ["P1", 2.5]])
)]
#[case::an_index_in_brackets(
    "source = prom.pump_pressure | HOUR | where job in [source = pumps | fields site] | fields @value",
    json!([[1.0], [2.5]])
)]
#[case::a_metric_in_brackets(
    "source = pumps | where site in [source = prom.pump_pressure | HOUR | fields job] | fields name",
    json!([["P1"]])
)]
#[case::about_the_row_around_it(
    "source = pumps as i | where exists [source = prom.pump_pressure as p | HOUR | where p.job = i.site] \
     | fields name",
    json!([["P1"]])
)]
#[tokio::test]
async fn metrics_and_indices_meet(#[case] query: &str, #[case] rows: Value) {
    let app = App::start().await;
    for (id, name, site) in [(1, "P1", "north"), (2, "P2", "west")] {
        let request = format!("PUT /pumps/_doc/{id}?refresh=true");
        app.ok(&request, Some(json!({"name": name, "site": site})))
            .await;
    }

    assert_eq!(app.rows(query).await.1, rows);
}

#[rstest]
#[case::a_query_that_fails(
    "source = prom.broken",
    500,
    "PrometheusClientException",
    "Request to Prometheus is Unsuccessful with code: 400. Error details: \
     {\"error\":\"parse error: unexpected end\",\"errorType\":\"bad_data\",\"status\":\"error\"}"
)]
#[case::no_prometheus(
    "source = prom.notjson",
    500,
    "PrometheusClientException",
    "Prometheus returned unexpected body, please verify your prometheus server setup."
)]
#[case::another_address(
    "source = prom.moved",
    500,
    "PrometheusClientException",
    "Request to Prometheus is Unsuccessful with code: 302. Error details: "
)]
#[case::another_table(
    "source = prom.information_schema.nope",
    400,
    "IllegalArgumentException",
    "Information Schema doesn't contain nope table"
)]
#[case::no_source(
    "source = nope.query_range('up', 1, 2, 3)",
    404,
    "DataSourceNotFoundException",
    "DataSource with name nope doesn't exist."
)]
#[tokio::test]
async fn what_fails_is_told(
    #[case] query: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] details: &str,
) {
    let app = App::start().await;

    let said = app.wrong(PPL, Some(asking(query))).await;

    assert_eq!(said, (status, kind.to_owned(), details.to_owned()));
}

#[rstest]
#[case::without_such_a_source("source = nope.pump_pressure", "no such index [nope.pump_pressure]")]
#[case::among_indices("source = prom.pump_pressure, x", "no such index [prom.pump_pressure]")]
#[case::alone("source = prom", "no such index [prom]")]
#[tokio::test]
async fn other_names_are_indices(#[case] query: &str, #[case] details: &str) {
    let app = App::start().await;

    let (status, _, said) = app.wrong(PPL, Some(asking(query))).await;

    assert_eq!((status, said.contains(details)), (404, true), "{said}");
    assert_eq!(app.heard().len(), 0);
}

#[tokio::test]
async fn a_source_that_is_off_is_not_asked() {
    let app = App::start().await;
    let off = json!({"name": "prom", "status": "disabled"});
    app.ok(&format!("PATCH {SOURCES}"), Some(off)).await;
    app.heard();

    let said = app
        .wrong(PPL, Some(asking("source = prom.pump_pressure")))
        .await;

    let why = "Datasource prom is disabled.";
    assert_eq!(
        said,
        (
            400,
            "DatasourceDisabledException".to_owned(),
            why.to_owned()
        )
    );
    assert_eq!(app.heard().len(), 0);
}

#[tokio::test]
async fn an_explanation_shows_the_query_in_promql() {
    let app = App::start().await;
    let explain = "POST /_plugins/_ppl/_explain";
    let query = "source = prom.pump_pressure | HOUR | stats avg(@value) by span(@timestamp, 1m), job | head 2";

    let shown = app.ok(explain, Some(asking(query))).await;

    let request = "PrometheusQueryRequest(promQl=avg by(job) (avg_over_time(pump_pressure{}[1m])), \
                   startTime=1704067200, endTime=1704070800, step=1m)";
    assert_eq!(
        shown["root"],
        json!({
            "name": "ProjectOperator",
            "description": {"fields": "[avg(@value), span(@timestamp,1m), job]"},
            "children": [{
                "name": "LimitOperator",
                "description": {"limit": 2, "offset": 0},
                "children": [{
                    "name": "PrometheusMetricScan", "description": {"request": request}, "children": []
                }],
            }],
        })
    );
    assert_eq!(app.ranges().len(), 0);

    let query = "source = prom.information_schema.tables | fields UNIT";
    let shown = app.ok(explain, Some(asking(query))).await;
    assert_eq!(
        shown["root"]["children"][0]["name"],
        "PrometheusSystemTableScan"
    );
}

#[rstest]
#[case::with_a_password(
    json!({
        "prometheus.auth.type": "basicauth", "prometheus.auth.username": "test-user",
        "prometheus.auth.password": "changeme",
    }),
    "Basic dGVzdC11c2VyOmNoYW5nZW1l"
)]
#[case::in_aws(
    json!({
        "prometheus.auth.type": "awssigv4", "prometheus.auth.region": "eu-north-1",
        "prometheus.auth.access_key": "test-access", "prometheus.auth.secret_key": "changeme",
    }),
    "AWS4-HMAC-SHA256 Credential=test-access/"
)]
#[tokio::test]
async fn the_server_is_signed_in_to(#[case] login: Value, #[case] expected: &str) {
    let app = App::bare().await;
    let source = app.source("prom", &login);
    app.ok(&format!("POST {SOURCES}"), Some(source)).await;

    app.rows("source = prom.pump_pressure").await;

    let heard = app.heard();
    assert_eq!(heard.len(), 2);
    for heard in heard {
        let shown = heard.headers["authorization"].to_str().expect("a text");
        assert!(shown.starts_with(expected), "{shown}");
        if expected.starts_with("AWS4") {
            assert!(shown.contains("/eu-north-1/aps/aws4_request"), "{shown}");
        }
    }
}
