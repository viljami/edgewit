//! Forests that find what is unusual in rows, and summaries of rows (ADR 0484).

use std::fmt::Write as _;

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::setup::{App, app};

/// A node with the index `load`: a wave of 200 documents, one a minute, with a peak at the end.
#[fixture]
async fn load(#[future(awt)] app: App) -> App {
    let mut lines = String::new();
    for n in 0..200_i32 {
        let load = if n == 199 {
            60.0
        } else {
            10.0 + (f64::from(n) / 3.0).sin()
        };
        let document = json!({"timestamp": format!("2023-01-01 {:02}:{:02}:00", n / 60, n % 60), "day": "1.1.2023", "load": load, "n": n});
        writeln!(
            lines,
            "{}\n{document}",
            json!({"index": {"_id": n.to_string()}})
        )
        .expect("text");
    }
    let sent = app.server.post("/load/_bulk?refresh=true").text(lines);
    sent.content_type("application/json")
        .await
        .assert_status_ok();
    app
}

fn search(fields: &[&str], parameters: &Value) -> Value {
    json!({"parameters": parameters, "input_index": ["load"],
        "input_query": {"_source": fields, "size": 1000, "sort": [{"n": "asc"}]}})
}

/// The column `name` of an answer.
fn column(answer: &Value, name: &str) -> Vec<Value> {
    let found = &answer["prediction_result"];
    let columns = found["column_metas"].as_array().expect("columns");
    let at = columns.iter().position(|column| column["name"] == name);
    let at = at.unwrap_or_else(|| panic!("no {name}"));
    let rows = found["rows"].as_array().expect("rows").iter();
    rows.map(|row| row["values"][at]["value"].clone()).collect()
}

/// The answer to a `_train_predict`, and that of the model that a `_train` makes for the same body.
async fn both(app: &App, algorithm: &str, body: Value) -> (Value, Value) {
    let at_once = format!("POST /_plugins/_ml/_train_predict/{algorithm}");
    let said = app.done(&at_once, body.clone()).await;
    let trained = app
        .done(
            &format!("POST /_plugins/_ml/_train/{algorithm}"),
            body.clone(),
        )
        .await;
    let id = trained["model_id"].as_str().expect("an id");
    let ask = format!("POST /_plugins/_ml/_predict/{algorithm}/{id}");
    (said, app.done(&ask, body).await)
}

#[rstest]
#[tokio::test]
async fn an_unusual_document_is_found(#[future(awt)] load: App) {
    let body = search(&["load"], &json!({"anomaly_score_threshold": 2}));
    let (said, asked) = both(&load, "batch_rcf", body).await;
    for answer in [said, asked] {
        let anomalous = column(&answer, "anomalous");
        let found: Vec<usize> = (0..200)
            .filter(|at| anomalous[*at] == json!(true))
            .collect();
        assert_eq!(found, [199]);
    }
}

#[rstest]
#[case::utc(json!({}), 1_672_542_300_000)]
#[case::elsewhere(json!({"time_zone": "Europe/Helsinki"}), 1_672_535_100_000)]
#[tokio::test]
async fn a_peak_in_time_is_found(
    #[future(awt)] load: App,
    #[case] parameters: Value,
    #[case] time: i64,
) {
    let body = search(&["timestamp", "load"], &parameters);
    let (said, asked) = both(&load, "fit_rcf", body).await;
    let grades = column(&said, "anomaly_grade");
    assert_eq!(grades[199], json!(1.0));
    assert!(
        grades[100..199].iter().all(|grade| *grade == json!(0.0)),
        "{grades:?}"
    );
    assert_eq!(column(&said, "timestamp")[185], json!(time));
    assert_eq!(column(&asked, "timestamp")[185], json!(time));
}

#[rstest]
#[tokio::test]
async fn days_are_times_too(#[future(awt)] load: App) {
    let given = json!({"time_field": "day", "date_format": "d.M.yyyy"});
    let (said, _) = both(&load, "fit_rcf", search(&["day", "load"], &given)).await;
    assert_eq!(column(&said, "day")[0], json!(1_672_531_200_000_i64));
}

#[rstest]
#[tokio::test]
async fn documents_are_summarized(#[future(awt)] load: App) {
    let body = search(&["load"], &json!({"max_k": 2, "initial_k": 10}));
    let (said, asked) = both(&load, "rcf_summarize", body).await;
    for answer in [said, asked] {
        let groups = column(&answer, "ClusterID");
        assert_eq!((&groups[0], groups.len()), (&json!(0), 200));
    }
}

const TIME: &str = "m_l_validation_exception";

#[rstest]
#[case::format(&["day", "load"], json!({"time_field": "day"}), 500, TIME, "Failed to parse timestamp 1.1.2023")]
#[case::zone(&["timestamp", "load"], json!({"time_zone": "Nowhere/Land"}), 400, "illegal_argument_exception",
    "Unknown time zone [Nowhere/Land]")]
#[case::kind(&["n", "load"], json!({"time_field": "n"}), 500, TIME,
    "Wrong data type of time field. Should use LONG or STRING, but got INTEGER")]
#[tokio::test]
async fn a_time_that_cannot_be_read(
    #[future(awt)] load: App,
    #[case] fields: &[&str],
    #[case] parameters: Value,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    for call in ["_train", "_train_predict"] {
        let body = search(fields, &parameters);
        let path = format!("POST /_plugins/_ml/{call}/fit_rcf");
        let (answered, answer) = load.call(&path, Some(body)).await;
        let error = &answer["error"];
        assert_eq!(
            (answered, &error["type"], &error["reason"]),
            (status, &json!(kind), &json!(reason))
        );
    }
}
