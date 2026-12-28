//! `_plugins/_sql` with window functions and with columns after `*`, where OpenSearch 3.10.1's SQL plugin answers as SQL says.
//! ADR 0418 has what it answers otherwise.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql/window-functions/>

use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, unique_name},
    ppl_rows::{names, put_docs},
    sql::sql,
    sql_full_text::line,
};

/// What each statement asks of the index `wn`.
const STATEMENTS: &[&str] = &[
    "SELECT id, ROW_NUMBER() OVER (ORDER BY id) FROM wn",
    "SELECT id, row_number() over(order by pay desc) AS r FROM wn",
    "SELECT id, team, RANK() OVER (PARTITION BY team ORDER BY pay) AS r FROM wn",
    "SELECT id, team, DENSE_RANK() OVER (PARTITION BY team ORDER BY pay DESC) AS r FROM wn",
    "SELECT id, team, RANK() OVER (ORDER BY pay DESC NULLS LAST) AS r FROM wn",
    "SELECT id, team, RANK() OVER (ORDER BY pay ASC NULLS LAST, id DESC) AS r FROM wn",
    "SELECT id, RANK() OVER () AS r FROM wn",
    "SELECT id, ROW_NUMBER() OVER () AS r FROM wn",
    "SELECT id, team, ROW_NUMBER() OVER (PARTITION BY team) AS r FROM wn",
    "SELECT id, team, SUM(pay) OVER (PARTITION BY team ORDER BY id) AS r FROM wn",
    "SELECT id, team, SUM(pay) OVER (PARTITION BY team) AS r FROM wn",
    "SELECT id, team, SUM(pay) OVER () AS r FROM wn",
    "SELECT id, team, SUM(pay) OVER (ORDER BY pay) AS r FROM wn",
    "SELECT id, team, AVG(pay) OVER (ORDER BY pay) AS r FROM wn",
    "SELECT id, team, COUNT(*) OVER (ORDER BY pay) AS r FROM wn",
    "SELECT id, team, COUNT(DISTINCT pay) OVER (ORDER BY pay) AS r FROM wn",
    "SELECT id, team, MAX(pay) OVER (PARTITION BY team ORDER BY id) AS r FROM wn",
    "SELECT id, team, MIN(d) OVER (PARTITION BY team ORDER BY id) AS r FROM wn",
    "SELECT id, STDDEV_POP(d) OVER (ORDER BY id) AS r FROM wn",
    "SELECT id, VAR_SAMP(d) OVER (ORDER BY id) AS r FROM wn",
    "SELECT id, MAX(team) OVER (ORDER BY id) AS r FROM wn",
    "SELECT id, MAX(at) OVER (ORDER BY id DESC) AS r FROM wn",
    "SELECT id, RANK() OVER (ORDER BY id) AS a, RANK() OVER (ORDER BY id DESC) AS b FROM wn",
    "SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS r FROM wn LIMIT 3",
    "SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS r FROM wn WHERE pay > 20",
    "SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS r FROM wn WHERE r > 2",
    "SELECT team, SUM(pay) AS s, RANK() OVER (ORDER BY s DESC) AS r FROM wn GROUP BY team",
    "SELECT team, RANK() OVER (ORDER BY team) AS r FROM wn GROUP BY team",
    "SELECT team, SUM(pay) AS s, SUM(s) OVER (ORDER BY team) AS r FROM wn GROUP BY team",
    "SELECT team, COUNT(*) AS c, ROW_NUMBER() OVER (ORDER BY team) AS r FROM wn GROUP BY team HAVING c > 1",
    "SELECT *, ROW_NUMBER() OVER (ORDER BY id) FROM wn LIMIT 2",
    "SELECT id, ROW_NUMBER() OVER (PARTITION BY pay > 30 ORDER BY id) AS r FROM wn",
    "SELECT id, ROW_NUMBER() OVER (PARTITION BY team, pay ORDER BY id) AS r FROM wn",
    "SELECT id, SUM(pay + 1) OVER (ORDER BY id) AS r FROM wn",
    "SELECT id, RANK() OVER (ORDER BY nope) FROM wn",
    "SELECT id, RANK() OVER (PARTITION BY nope) FROM wn",
    "SELECT r, id FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY id DESC) AS r FROM wn) AS x WHERE r < 3",
    "SELECT r, id FROM (SELECT id, RANK() OVER (PARTITION BY team ORDER BY id DESC) AS r, team FROM wn) x WHERE r = 1",
    "SELECT id, SUM(pay) OVER (PARTITION BY team ORDER BY id) AS a, RANK() OVER (ORDER BY id) AS b FROM wn",
    "SELECT id AS i, RANK() OVER (ORDER BY i DESC) AS b FROM wn",
    "SELECT a.id, RANK() OVER (ORDER BY a.id DESC) AS b FROM wn a",
    "SELECT RANK() OVER (ORDER BY id) AS id FROM wn LIMIT 2",
    "SELECT SUM(pay), RANK() OVER (ORDER BY SUM(pay)) AS r FROM wn",
    "SELECT *, id AS x, pay + 1 FROM wn LIMIT 2",
    "SELECT id, AVG(at) OVER (ORDER BY id) AS r FROM wn",
    "SELECT id, SUM(team) OVER (ORDER BY id) AS r FROM wn",
    "SELECT id, SUM(id) OVER (ORDER BY id) AS r FROM wn",
    "SELECT id, STDDEV_SAMP(d) OVER (PARTITION BY team ORDER BY id) AS r FROM wn",
    "SELECT id, VAR_POP(d) OVER (ORDER BY id) AS r FROM wn",
    "SELECT id, ROW_NUMBER() OVER (ORDER BY team, id DESC) AS r FROM wn",
    "SELECT id, ROW_NUMBER() OVER (PARTITION BY team ORDER BY pay NULLS LAST, id) AS r FROM wn",
    "SELECT id, RANK() OVER (PARTITION BY SUBSTRING(team, 1, 1) ORDER BY id) AS r FROM wn",
    "SELECT id, COUNT(*) OVER (PARTITION BY team) AS r FROM wn WHERE nope = 1",
    "SELECT RANK() OVER (ORDER BY id) FROM wn WHERE id > 100",
    "SELECT id, dense_rank ( ) OVER ( ORDER BY id ) FROM wn LIMIT 1",
    "SELECT RANK() OVER (ORDER BY id) AS r FROM wn GROUP BY id",
    "SELECT team, id, RANK() OVER (ORDER BY id) AS r FROM wn GROUP BY team",
    "SELECT team, COUNT(*) AS c, SUM(id) OVER (ORDER BY team) AS r FROM wn GROUP BY team, id",
    "SELECT id, ROW_NUMBER() OVER (ORDER BY id) r FROM wn LIMIT 1",
    "SELECT team, COUNT(*) AS c, RANK() OVER (ORDER BY team DESC) AS r FROM wn GROUP BY team ORDER BY c DESC",
    "SELECT x.r, COUNT(*) FROM (SELECT DENSE_RANK() OVER (ORDER BY team) AS r FROM wn) x GROUP BY x.r",
    "SELECT team, pay, SUM(d) OVER (PARTITION BY team ORDER BY pay NULLS LAST) AS r FROM wn",
    "SELECT id, MAX(d + 1) OVER (ORDER BY id) AS r FROM wn",
    "SELECT id, MIN(at) OVER (PARTITION BY team) AS r FROM wn",
    "SELECT id, SUM(pay) OVER (ORDER BY id) AS r FROM wn WHERE team = 'red' LIMIT 2",
];

#[tokio::test]
async fn each_row_gets_a_value_from_the_others() {
    let index = unique_name("sql-windows");
    let mapping = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "id": {"type": "integer"}, "team": {"type": "keyword"}, "pay": {"type": "long"}, "d": {"type": "double"},
        "at": {"type": "date"}, "t": {"type": "text"},
    }}});
    let docs: Vec<Value> = vec![
        json!({"id": 1, "team": "red", "pay": 50, "d": 1.5, "at": "2024-01-01", "t": "some words"}),
        json!({"id": 2, "team": "red", "pay": 30, "d": 2.5, "at": "2024-01-02", "t": "more words"}),
        json!({"id": 3, "team": "blue", "pay": 30, "at": "2024-01-03", "t": "some words"}),
        json!({"id": 4, "team": "red", "pay": 50, "d": 0.5, "at": "2024-01-04", "t": "more words"}),
        json!({"id": 5, "team": "blue", "d": 4.0, "at": "2024-01-05", "t": "some words"}),
        json!({"id": 6, "pay": 20, "d": 1.0, "at": "2024-01-06", "t": "more words"}),
        json!({"id": 7, "team": "blue", "pay": 70, "d": 1.0, "at": "2024-01-07", "t": "some words"}),
        json!({"id": 8, "team": "red", "at": "2024-01-08", "t": "more words"}),
    ];
    put_docs(&index, &mapping, &docs).await;
    let mut answers = Vec::new();
    for statement in STATEMENTS {
        let answer = sql("", &statement.replace(" wn", &format!(" {index}"))).await;
        answers.push(format!(
            "{statement}\n    {}\n    {}",
            names(&answer.1),
            line(&answer)
        ));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!("sql_windows", answers.join("\n"));
}
