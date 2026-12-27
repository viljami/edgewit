//! Index rollup jobs whose bodies, runs and searches OpenSearch 3.10.1 answers as listed (ADR 0393). Edgewit's own tests
//! read the same lists.
//! <https://docs.opensearch.org/3.10/im-plugin/index-rollups/index/>

use std::time::Duration;

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, created, ok},
    index::{delete_index_quietly, put_index, unique_name},
    ism_listed::told,
    listed::none,
};

const BODIES: &str = include_str!("../../../edgewit-core/src/rollup/bodies.json");
const RUNS: &str = include_str!("../../../edgewit-core/src/rollup/runs.json");
const JOBS: &str = "/_plugins/_rollup/jobs";

/// `reason` with the interval units in the order of the list: OpenSearch has another one after every start.
fn in_order(reason: &str) -> String {
    const START: &str = ", expects [";
    const UNITS: [&str; 4] = ["Hours", "Seconds", "Days", "Minutes"];
    let Some((before, names)) = reason.split_once(START) else {
        return reason.to_owned();
    };
    let mut names: Vec<&str> = names.trim_end_matches(']').split(", ").collect();
    names.sort_by_key(|name| UNITS.iter().position(|unit| unit == name));
    format!("{before}{START}{}]", names.join(", "))
}

/// What the job `id` of `body` is, with a `T` for the times of now, or its error.
async fn shown(id: &str, body: &str) -> Value {
    let path = format!("{JOBS}/{id}");
    let (status, answer) = call("PUT", &path, Some(body)).await;
    if status != StatusCode::CREATED {
        let mut refused = told(&answer["error"]);
        if let Some(Value::String(reason)) = refused.get_mut("reason") {
            *reason = in_order(reason);
        }
        return refused;
    }
    let mut shown = ok("GET", &path, None).await["rollup"].take();
    call("DELETE", &path, None).await;
    shown["rollup_id"] = json!("rpj");
    for at in [
        "/last_updated_time",
        "/enabled_time",
        "/schedule/interval/start_time",
    ] {
        if let Some(time) = shown.pointer_mut(at)
            && time.as_i64() > Some(1_000_000_000_000)
        {
            *time = json!("T");
        }
    }
    shown
}

#[tokio::test]
async fn a_job_is_read_as_listed() {
    let id = unique_name("rollup-read");
    let list: Vec<(String, Value)> = serde_json::from_str(BODIES).unwrap();
    let plain = &list[0].1;
    let mut others = Vec::new();
    for (at, (body, expected)) in list.iter().enumerate() {
        let mut found = shown(&id, body).await;
        if at > 0 && found.get("rollup_id").is_some() {
            let shown = found.as_object_mut().unwrap();
            shown.retain(|name, value| *value != plain[name]);
        }
        if found != *expected {
            others.push(format!("{body}\n  {expected}\n  {found}"));
        }
    }
    none(&others);
}

/// Creates the jobs of `runs`, whose names start with `name`, waits for them and compares what they came to.
async fn run(name: &str, runs: &[Value], others: &mut Vec<String>) {
    for run in runs {
        let id = format!("{name}-{}", run[0].as_str().unwrap());
        let mut job = json!({
            "source_index": format!("{name}-source"), "target_index": format!("{name}-t-{}", run[0].as_str().unwrap()),
            "description": "d", "page_size": 100,
            "schedule": {"interval": {"period": 1, "unit": "Seconds", "start_time": 0}}
        });
        for (key, value) in run[1].as_object().unwrap() {
            job[key] = value.clone();
        }
        let body = json!({ "rollup": job }).to_string();
        let (status, answer) = call("PUT", &format!("{JOBS}/{id}"), Some(&body)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    for run in runs {
        let id = format!("{name}-{}", run[0].as_str().unwrap());
        let mut state = Value::Null;
        for _ in 0..240 {
            let explained = ok("GET", &format!("{JOBS}/{id}/_explain"), None).await;
            state = explained[&id]["rollup_metadata"].clone();
            if state["status"] == "finished" || state["status"] == "failed" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        call("DELETE", &format!("{JOBS}/{id}"), None).await;
        let counts = &state["stats"];
        let found = json!({
            "status": state["status"], "failure": state["failure_reason"], "pages": counts["pages_processed"],
            "documents": counts["documents_processed"], "rollups": counts["rollups_indexed"],
        });
        if found != run[2] {
            others.push(format!("{id}\n  {}\n  {found}", run[2]));
        }
    }
}

#[tokio::test]
async fn jobs_and_searches_come_to_what_is_listed() {
    let name = unique_name("rl");
    let list: Value = serde_json::from_str(&RUNS.replace("rl-", &format!("{name}-"))).unwrap();
    let source = format!("{name}-source");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": list["mappings"]});
    put_index(&source, Some(&body)).await;
    for (id, document) in list["documents"].as_array().unwrap().iter().enumerate() {
        let path = format!("/{source}/_doc/{id}");
        created("PUT", &path, &document.to_string()).await;
    }
    ok("POST", &format!("/{source}/_refresh"), None).await;
    for (index, body) in list["indices"].as_object().unwrap() {
        put_index(index, Some(body)).await;
    }

    let mut others = Vec::new();
    for runs in list["runs"].as_array().unwrap() {
        run(&name, runs.as_array().unwrap(), &mut others).await;
        // The next ones may read the targets of these.
        ok("POST", &format!("/{name}-*/_refresh"), None).await;
    }
    for case in list["searches"].as_array().unwrap() {
        let path = format!("/{}/_search", case[0].as_str().unwrap());
        let (status, answer) = call("POST", &path, Some(&case[1].to_string())).await;
        let found = answer.get("error").map_or_else(
            || json!({"total": answer["hits"]["total"]["value"], "aggregations": answer.get("aggregations")}),
            |error| {
                let reason = error.pointer("/failed_shards/0/reason").unwrap_or(error);
                json!({"status": status.as_u16(), "type": reason["type"], "reason": reason["reason"]})
            },
        );
        if found != case[2] {
            others.push(format!("{} {}\n  {}\n  {found}", case[0], case[1], case[2]));
        }
    }
    let made = ok(
        "GET",
        &format!("/_cat/indices/{name}-*?h=index&format=json"),
        None,
    )
    .await;
    for index in made.as_array().unwrap() {
        delete_index_quietly(index["index"].as_str().unwrap()).await;
    }
    none(&others);
}
