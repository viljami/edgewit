//! Expressions in SQL's `GROUP BY`, `HAVING` and aggregates, and in PPL's `stats`, as OpenSearch 3.10.1's SQL plugin
//! answers them on the documents of `sql_functions.rs`.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql/aggregations/>

use reqwest::StatusCode;
use serde_json::Value;

use crate::{
    index::delete_index_quietly,
    sql::sql,
    sql_functions::{ppl, values},
};

/// Statements with `$` for the index.
const SQL: &[&str] = &[
    // Keys.
    "SELECT year(ts), count(*) FROM $ GROUP BY year(ts)",
    "SELECT year(ts) + 1, count(*) FROM $ GROUP BY year(ts)",
    "SELECT year(ts) y, k FROM $ GROUP BY year(ts), k ORDER BY y DESC, k",
    "SELECT date(ts), count(*) FROM $ GROUP BY date(ts)",
    "SELECT time(ts), hour(ts), count(*) FROM $ GROUP BY time(ts), hour(ts)",
    "SELECT date_format(ts, '%Y-%m') m, count(*) FROM $ GROUP BY m",
    "SELECT upper(k), count(*) FROM $ GROUP BY 1",
    "SELECT n % 2 AS m, sum(n) FROM $ GROUP BY m",
    "SELECT not b, count(*) FROM $ GROUP BY not b",
    "SELECT 'x' AS a, count(*) FROM $ GROUP BY a",
    "SELECT case when n > 1 then 'big' else 'small' end AS s, count(*) FROM $ GROUP BY s",
    "SELECT cast(n AS string) s, count(*) FROM $ GROUP BY s",
    "SELECT upper(k) FROM $ GROUP BY k ORDER BY k",
    "SELECT k, n + 1 FROM $ GROUP BY k",
    "SELECT count(*) FROM $ WHERE n + 1 > 2 GROUP BY k ORDER BY k NULLS LAST",
    // Aggregates.
    "SELECT k, sum(n * 2), avg(f + n), sum(f + 1) FROM $ GROUP BY k",
    "SELECT sum(n * 2), count(f + 1), max(abs(n)), avg(length(k)) FROM $",
    "SELECT max(date(ts)), min(time(ts)), max(ts), min(ts) FROM $",
    "SELECT avg(ts), avg(date(ts)), avg(time(ts)) FROM $",
    "SELECT k, sum(n) / count(*), avg(n) + 1, abs(max(n)) FROM $ GROUP BY k",
    "SELECT date_format(max(ts), '%Y') FROM $",
    "SELECT stddev(n), std(n), variance(n), var_pop(n), var_samp(f), stddev_samp(f) FROM $",
    "SELECT percentile(n, 50), percentile(f, 90) FROM $",
    "SELECT k, percentile(n, 50) FROM $ GROUP BY k",
    "SELECT sum(case when n > 1 then 1 else 0 end) AS big, count(case when n > 1 then 1 end) FROM $",
    "SELECT count(DISTINCT upper(k)), count(DISTINCT  k), count( * ), MAX( n ) FROM $",
    "SELECT k, count(*) FILTER(WHERE f IS NULL) n0, count(DISTINCT n) FILTER(WHERE n > 0) FROM $ GROUP BY k",
    "SELECT count(*), max(n), sum(n), sum(f), avg(n), count(DISTINCT n), var_samp(n) FROM $ WHERE n + 1 > 100",
    "SELECT max(ts), max(n) + 1 FROM $ WHERE n > 100",
    "SELECT count(1), sum(1), avg(2), max(3) FROM $",
    // Groups that are left, and their order.
    "SELECT k, count(*) c FROM $ GROUP BY k HAVING c + 1 > 2",
    "SELECT upper(k) u, count(*) FROM $ GROUP BY u HAVING u = 'A'",
    "SELECT k, count(*) FROM $ GROUP BY k HAVING k = 'a' OR NOT (sum(n) > 2)",
    "SELECT count(*) FROM $ HAVING count(*) > 100",
    "SELECT k FROM $ HAVING k = 'a'",
    "SELECT k FROM $ GROUP BY k ORDER BY sum(n) DESC LIMIT 2",
    "SELECT count(*) + 1 AS x, k FROM $ GROUP BY k ORDER BY x DESC, k",
    "SELECT max(n) FROM $ LIMIT 1 OFFSET 1",
    // Rows once.
    "SELECT DISTINCT upper(k) FROM $",
    "SELECT DISTINCT k AS z, n % 2 AS m FROM $ ORDER BY z, m",
    "SELECT DISTINCT n + 1 FROM $ WHERE abs(n) > 1 LIMIT 2",
    // What is refused.
    "SELECT max(n), n FROM $",
    "SELECT max(n), upper(k) FROM $",
    "SELECT sum(k) FROM $ GROUP BY n",
    "SELECT avg(b) FROM $",
    "SELECT max(b) FROM $",
    "SELECT var_pop(k) FROM $",
    "SELECT percentile(k, 50) FROM $",
    "SELECT max(ts) - interval 1 day FROM $",
    "SELECT k, count(*) FROM $ GROUP BY 3",
    "SELECT k FROM $ GROUP BY nope",
    "SELECT k FROM $ GROUP BY k HAVING nope = 1",
];

const PPL: &[&str] = &[
    // Steps.
    "stats count() by span(n, 2)",
    "stats count() by span(n, 1.5)",
    "stats sum(n) by span(f, 0.5)",
    "stats count() as c by span(ts, 1y) as y",
    "stats count() by span(ts, 1month)",
    "stats count() by span(ts, 1q)",
    "stats count() by span(ts, 1w)",
    "stats count() by span(ts, 3d)",
    "stats count() by span(ts, 1d) as day, b",
    "stats count() by span(ts, 5h)",
    "stats count() by span(ts, 30m)",
    "stats count() by span(ts, 10s) as x, k",
    "stats count() by span(ts, 100ms)",
    "stats count() by span(ts, 5)",
    "stats count() by k, span(n, 5)",
    "stats count() by span(n, 0)",
    // Aggregates.
    "stats sum(n * 2), avg(f + n) by k",
    "stats count(eval(n > 1)) as c, count(eval(n > 100)) by k",
    "stats count, count( n ), avg( n+1 )",
    "stats distinct_count(k), dc(n), c(), count(f), values(k), list(k)",
    "stats distinct_count_approx(k), max(n + 1), min(upper(k))",
    "stats var_pop(n), var_samp(n), stddev_pop(n), stddev_samp(n)",
    "stats percentile(n, 50), median(n), first(n), last(n)",
    "stats percentile(f, 90) by b",
    "stats list(n), values(n), list(f) by b",
    "stats list(k), values(b), values(ts), list(ts)",
    "stats max(ts), min(ts), first(ts), last(k) by b",
    "stats min(k), max(k), max(b), count(t), dc(t)",
    "stats sum(k)",
    "stats var_pop(k)",
    "stats avg(ts)",
    "stats sum(b)",
    "where n > 100 | stats var_pop(n), dc(n), list(n), values(k), percentile(n, 50)",
    // After other commands.
    "eval u = upper(k) | stats count() by u",
    "eval m = n % 2 | stats sum(n), count() by m, k | sort - `sum(n)`",
    "where n + 1 > 2 | stats count() by k",
    "rename n as x | stats sum(x) by k",
    "fields k | stats count() by k",
    "fields k | stats sum(n) by k",
    "dedup k | stats sum(n)",
    "sort n | head 2 | stats sum(n) by k",
    "head 5 | stats avg(f), max(f), min(k), count(f), dc(k), sum(f) by b",
    "head 5 | where n > 100 | stats var_pop(n), dc(n), sum(n), sum(f), min(n)",
    "stats count() by k | stats count() as groups, sum(k)",
    "stats count() by k | stats sum(`count()`)",
    "stats count() as c by k | stats max(c), avg(c)",
    "stats count() by span(ts, 1d) as d | stats count() by d",
    // Names and settings.
    "stats count() by k, k",
    "stats count() as c, count() as c",
    "stats partitions=2 bucket_nullable=false count() by f",
    "stats count() by nope",
    "stats sum(nope)",
];

/// The columns with their types, and the rows of an answer, or its error.
fn shown((status, answer): &(StatusCode, Value)) -> String {
    if *status != StatusCode::OK {
        let error = &answer["error"];
        let details = error["details"].as_str().unwrap_or_default();
        return format!("{status} {}: {details}", error["type"]);
    }
    let columns = answer["schema"].as_array().into_iter().flatten();
    let columns: Vec<String> = columns
        .map(|column| {
            let name = |key: &str| column[key].as_str();
            let shown = name("alias").or(name("name")).unwrap_or_default();
            format!("{shown}: {}", name("type").unwrap_or_default())
        })
        .collect();
    format!("{} | {}", columns.join(", "), answer["datarows"])
}

#[tokio::test]
async fn groups_by_expressions() {
    let index = values("sql-groups").await;
    let mut lines = Vec::new();
    for statement in SQL {
        let answer = sql("", &statement.replace('$', &index)).await;
        lines.push(format!("{statement}\n  {}", shown(&answer)));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(lines.join("\n"));
}

#[tokio::test]
async fn stats_by_steps_and_of_expressions() {
    let index = values("ppl-groups").await;
    let mut lines = Vec::new();
    for commands in PPL {
        let answer = ppl(&format!("source={index} | {commands}")).await;
        lines.push(format!("{commands}\n  {}", shown(&answer)));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(lines.join("\n"));
}
