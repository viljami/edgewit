//! Changing, listing and explaining index rollup jobs as OpenSearch 3.10.1 does (ADR 0393).
//! <https://docs.opensearch.org/3.10/im-plugin/index-rollups/rollup-api/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, created, ok},
    index::unique_name,
};

const JOBS: &str = "/_plugins/_rollup/jobs";

/// A job that waits for a day before it runs.
fn job(description: &str, more: &Value) -> String {
    let mut job = json!({
        "source_index": "rollup-nowhere", "target_index": "rollup-nowhere-r", "description": description,
        "enabled": false, "page_size": 10, "schedule": {"interval": {"period": 1, "unit": "Days"}},
        "dimensions": [
            {"date_histogram": {"source_field": "t", "calendar_interval": "1M", "timezone": "Europe/Helsinki"}},
            {"terms": {"source_field": "s", "target_field": "s2"}}
        ]
    });
    for (name, value) in more.as_object().unwrap() {
        job[name] = value.clone();
    }
    json!({ "rollup": job }).to_string()
}

fn error(answer: &Value) -> (&str, &str) {
    let error = &answer["error"];
    (
        error["type"].as_str().unwrap(),
        error["reason"].as_str().unwrap(),
    )
}

#[tokio::test]
async fn a_job_is_replaced_by_its_version() {
    let id = unique_name("rollup-new");
    let path = format!("{JOBS}/{id}");
    let new = job("one", &json!({}));
    let missing = format!("{path}?if_seq_no=1&if_primary_term=1");
    let other = job("other", &json!({}));
    created("PUT", &format!("{path}-other"), &other).await;
    let (status, answer) = call("PUT", &missing, Some(&new)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error(&answer), ("status_exception", "Rollup not found"));

    let made = created("PUT", &path, &new).await;
    let (seq_no, term) = (
        made["_seq_no"].as_i64().unwrap(),
        made["_primary_term"].as_i64().unwrap(),
    );
    let version =
        |seq_no: i64, term: i64| format!("{path}?if_seq_no={seq_no}&if_primary_term={term}");
    let changed = job(
        "two",
        &json!({"page_size": 20, "delay": 5, "schedule": {"cron": {"expression": "0 1 * * *", "timezone": "UTC"}}}),
    );
    let (status, answer) = call("PUT", &version(seq_no, term), Some(&changed)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["_version"], 2);
    let kept = ok("GET", &path, None).await;
    let shown = &kept["rollup"];
    assert_eq!(
        json!([
            shown["description"],
            shown["page_size"],
            shown["delay"],
            shown["schedule"]
        ]),
        json!(["two", 20, 5, {"cron": {"expression": "0 1 * * *", "timezone": "UTC"}}])
    );

    let (status, answer) = call("PUT", &version(seq_no, term), Some(&changed)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    let (kind, why) = error(&answer);
    assert_eq!(kind, "version_conflict_engine_exception");
    let expected = format!(
        "[{id}]: version conflict, required seqNo [{seq_no}], primary term [{term}]. current document has seqNo [{}] \
         and primary term [{term}]",
        kept["_seq_no"]
    );
    assert_eq!(why, expected);

    // Without both parameters the job would be a new one.
    let (status, answer) = call("PUT", &format!("{path}?if_seq_no={seq_no}"), Some(&changed)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    let expected =
        format!("[{id}]: version conflict, document already exists (current version [2])");
    assert_eq!(error(&answer).1, expected);

    let other = json!({"continuous": true, "source_index": "rollup-a", "target_index": "rollup-b", "routing_field": "s",
        "dimensions": [{"date_histogram": {"source_field": "t", "fixed_interval": "1h"}}, {"terms": {"source_field": "s"}}],
        "metrics": [{"source_field": "v", "metrics": [{"min": {}}]}]});
    let current = version(kept["_seq_no"].as_i64().unwrap(), term);
    let (status, answer) = call("PUT", &current, Some(&job("three", &other))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        error(&answer),
        (
            "status_exception",
            "Not allowed to modify [continuous, dimensions, metrics, source_index, target_index, routing_field]"
        )
    );
    for id in [id.clone(), format!("{id}-other")] {
        ok("DELETE", &format!("{JOBS}/{id}"), None).await;
    }
}

#[tokio::test]
async fn jobs_are_listed_and_explained_by_their_names() {
    let name = unique_name("rollup-list");
    for (at, description) in ["zebra", "ant", "mole"].iter().enumerate() {
        let path = format!("{JOBS}/{name}-{at}");
        created("PUT", &path, &job(description, &json!({}))).await;
    }
    let listed = |params: &str| format!("{JOBS}?search={name}{params}");
    let names = |answer: &Value| -> Vec<String> {
        let jobs = answer["rollups"].as_array().unwrap().iter();
        jobs.map(|job| job["_id"].as_str().unwrap().replace(&name, ""))
            .collect()
    };
    let all = ok("GET", &listed("&sortField=rollup.rollup_id.keyword"), None).await;
    assert_eq!(
        (all["total_rollups"].clone(), names(&all)),
        (json!(3), vec!["-0".into(), "-1".into(), "-2".into()])
    );
    let page = "&from=1&size=1&sortField=rollup.rollup_id.keyword&sortDirection=desc";
    let page = ok("GET", &listed(page), None).await;
    assert_eq!(
        (page["total_rollups"].clone(), names(&page)),
        (json!(3), vec!["-1".to_owned()])
    );
    let none = ok("GET", &listed("nothing"), None).await;
    assert_eq!(none, json!({"total_rollups": 0, "rollups": []}));

    let state = json!({"metadata_id": null, "rollup_metadata": null});
    let explained = ok("GET", &format!("{JOBS}/{name}-*/_explain"), None).await;
    assert_eq!(
        explained,
        json!({format!("{name}-0"): state, format!("{name}-1"): state, format!("{name}-2"): state})
    );
    let explained = ok("GET", &format!("{JOBS}/{name}-1,{name}-9/_explain"), None).await;
    assert_eq!(
        explained,
        json!({format!("{name}-1"): state, format!("{name}-9"): null})
    );
    for at in 0..3 {
        ok("DELETE", &format!("{JOBS}/{name}-{at}"), None).await;
    }
}

#[rstest]
#[case("size=x", "Failed to parse int parameter [size] with value [x]")]
#[case("from=1.5", "Failed to parse int parameter [from] with value [1.5]")]
#[case(
    "sortDirection=up",
    "No enum constant org.opensearch.search.sort.SortOrder.UP"
)]
#[tokio::test]
async fn a_list_refuses_what_it_cannot_use(#[case] params: &str, #[case] reason: &str) {
    let (status, answer) = call("GET", &format!("{JOBS}?{params}"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(error(&answer), ("illegal_argument_exception", reason));
}
