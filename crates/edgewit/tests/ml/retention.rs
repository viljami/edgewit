//! Memories that run out (ADR 0370). What OpenSearch 3.10.1 answers is in the compatibility tests.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rstest::rstest;
use serde_json::{Value, json};

use crate::setup::{App, app, reason};

const API: &str = "/_plugins/_ml/memory_containers";
const JOB: &str = "/.plugins-ml-jobs/_doc/MEMORY_RETENTION";
const DAY: u64 = 24 * 60 * 60 * 1000;

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("now");
    u64::try_from(now.as_millis()).expect("a time")
}

/// Changes the settings of the cluster for memories that run out.
async fn set(app: &App, settings: &[(&str, Value)]) {
    let named = settings.iter().map(|(name, value)| {
        let name = format!("plugins.ml_commons.memory.{name}");
        (name, value.clone())
    });
    let named: serde_json::Map<_, _> = named.collect();
    app.done("PUT /_cluster/settings", json!({"persistent": named}))
        .await;
}

/// Makes the container `id` with indices of the user's own.
async fn make(app: &App, id: &str, more: Value) {
    let mut configuration = json!({"index_prefix": "box", "use_system_index": false});
    let more = more.as_object().expect("fields").clone();
    configuration.as_object_mut().expect("fields").extend(more);
    let body = json!({"name": id, "memory_container_id": id, "configuration": configuration});
    app.done(&format!("POST {API}/_create"), body).await;
}

/// Puts memories in the container `id`: their kinds, their ids and what else they have.
async fn put(app: &App, id: &str, memories: &[(&str, &str, Value)]) {
    for (kind, name, memory) in memories {
        let mut memory = memory.clone();
        memory["memory_container_id"] = json!(id);
        let path = format!("PUT /box-memory-{kind}/_doc/{name}?refresh=true");
        let (status, answer) = app.call(&path, Some(memory)).await;
        assert_eq!(status, 201, "{answer}");
    }
}

/// The ids of the memories of `kind`, when they are `count`.
async fn left(app: &App, kind: &str, count: usize) -> Vec<String> {
    let mut ids = Vec::new();
    for _ in 0..400 {
        let search = json!({"size": 10_000, "_source": false, "sort": ["_id"]});
        let found = app
            .done(&format!("POST /box-memory-{kind}/_search"), search)
            .await;
        let hits = found["hits"]["hits"].as_array().expect("hits");
        ids = hits
            .iter()
            .map(|hit| hit["_id"].as_str().expect("an id").to_owned())
            .collect();
        if ids.len() == count {
            return ids;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("not {count} memories in {kind}: {ids:?}")
}

async fn dry_run(app: &App, id: &str) -> Value {
    app.done(&format!("POST {API}/{id}/_retention/_dry_run"), json!({}))
        .await
}

/// Has a run begin: whether one did, and its status.
async fn execute(app: &App) -> (bool, String) {
    let (status, answer) = app
        .call(&format!("POST {API}/_retention/_execute"), None)
        .await;
    assert_eq!(status, 200, "{answer}");
    let began = answer["triggered"].as_bool().expect("a flag");
    (
        began,
        answer["status"].as_str().expect("a status").to_owned(),
    )
}

/// When the job ran last, once `is_there` says whether that is known.
async fn last_run(app: &App, is_there: bool) -> Value {
    for _ in 0..400 {
        let (status, job) = app.call(&format!("GET {JOB}"), None).await;
        if (status == 200) == is_there {
            return job["_source"]["schedule"]["interval"]["start_time"].clone();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the last run: {is_there}")
}

#[rstest]
#[tokio::test]
async fn the_job_runs_when_it_is_time(#[future(awt)] app: App) {
    set(
        &app,
        &[
            ("retention_enabled", json!(true)),
            ("retention_job_interval_hours", json!(2)),
        ],
    )
    .await;
    make(
        &app,
        "a",
        json!({"retention_policy": {"sessions": {"retention_days": 1}}}),
    )
    .await;
    put(
        &app,
        "a",
        &[
            (
                "sessions",
                "old",
                json!({"last_updated_time": now() - 2 * DAY}),
            ),
            ("sessions", "new", json!({"last_updated_time": now()})),
        ],
    )
    .await;
    // Turned on, it first leaves time for a dry run.
    let began = last_run(&app, true).await.as_u64().expect("a time");
    assert!(now() - began < 60_000);
    assert_eq!(left(&app, "sessions", 2).await, ["new", "old"]);
    // One that is almost due does not run.
    let last =
        |minutes: u64| json!({"schedule": {"interval": {"start_time": now() - minutes * 60_000}}});
    app.done(&format!("PUT {JOB}?refresh=true"), last(119))
        .await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(left(&app, "sessions", 2).await, ["new", "old"]);
    app.done(&format!("PUT {JOB}?refresh=true"), last(121))
        .await;
    assert_eq!(left(&app, "sessions", 1).await, ["new"]);
    let ran = last_run(&app, true).await.as_u64().expect("a time");
    assert!(now() - ran < 60_000);
    // Off, it forgets when it ran, so that turning it on leaves time again.
    set(&app, &[("retention_enabled", json!(false))]).await;
    last_run(&app, false).await;
}

#[rstest]
#[tokio::test]
async fn a_cluster_has_rules_for_containers_without(#[future(awt)] app: App) {
    make(&app, "older", json!({})).await;
    make(&app, "free", json!({"retention_policy": null})).await;
    set(
        &app,
        &[
            ("retention_enabled", json!(true)),
            ("default_session_max_count", json!(3)),
        ],
    )
    .await;
    make(&app, "newer", json!({})).await;
    make(
        &app,
        "own",
        json!({"retention_policy": {"history": {"max_count": 1}}}),
    )
    .await;
    let rules = async |id: &str| app.seen(&format!("{API}/{id}")).await["configuration"].clone();
    let cluster = json!({"sessions": {"max_count": 3}});
    assert_eq!(rules("newer").await["retention_policy"], cluster);
    let own = json!({"history": {"max_count": 1}});
    assert_eq!(rules("own").await["retention_policy"], own);
    assert_eq!(rules("older").await.get("retention_policy"), None);
    assert_eq!(dry_run(&app, "older").await["policy_source"], "default");
    assert_eq!(execute(&app).await, (true, "triggered".to_owned()));
    let mut older = Value::Null;
    for _ in 0..200 {
        older = rules("older").await["retention_policy"].clone();
        if !older.is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(older, cluster);
    let after = dry_run(&app, "older").await;
    assert_eq!(after["policy_source"], "stored");
    assert!(
        after["warnings"][0]
            .as_str()
            .is_some_and(|text| text.contains("grace window")),
        "{after}"
    );
    assert_eq!(
        rules("free").await.get("retention_policy"),
        Some(&Value::Null)
    );
}

/// More than are looked at together, and another container in the same indices.
#[rstest]
#[tokio::test]
async fn many_memories_run_out(#[future(awt)] app: App) {
    set(
        &app,
        &[
            ("retention_enabled", json!(true)),
            ("retention_job_throttle_seconds", json!(2)),
        ],
    )
    .await;
    make(
        &app,
        "a",
        json!({"retention_policy": {"sessions": {"max_count": 5}}}),
    )
    .await;
    make(&app, "b", json!({})).await;
    let mut lines = String::new();
    for n in 0..2505 {
        let session =
            json!({"memory_container_id": "a", "last_updated_time": 1_700_000_000_000_u64 + n});
        let words = json!({"memory_container_id": "a", "session_id": format!("s{n:04}")});
        let id = json!({"index": {"_index": "box-memory-sessions", "_id": format!("s{n:04}")}});
        let word = json!({"index": {"_index": "box-memory-working", "_id": format!("w{n:04}")}});
        lines.extend([id, session, word, words].map(|line| format!("{line}\n")));
    }
    let sent = app.server.post("/_bulk?refresh=true").text(lines);
    let sent = sent.content_type("application/x-ndjson").await;
    assert_eq!(sent.status_code(), 200);
    put(
        &app,
        "b",
        &[("sessions", "other", json!({"last_updated_time": 1}))],
    )
    .await;
    let would = dry_run(&app, "a").await;
    assert_eq!(would["would_delete"]["sessions"]["total"], 2500, "{would}");
    assert_eq!(
        would["would_delete"]["working_memory"]["by_reason"]["cascade"],
        2500
    );
    assert_eq!(execute(&app).await.1, "triggered");
    let stay = left(&app, "sessions", 6).await;
    assert_eq!(stay, ["other", "s2500", "s2501", "s2502", "s2503", "s2504"]);
    assert_eq!(left(&app, "working", 5).await[0], "w2500");
    // The run still rests.
    assert_eq!(execute(&app).await, (false, "already_running".to_owned()));
}

#[rstest]
#[tokio::test]
async fn words_without_a_conversation_run_out(#[future(awt)] app: App) {
    set(
        &app,
        &[
            ("retention_enabled", json!(true)),
            ("working_memory_ttl_days", json!(3)),
            ("orphan_ttl_days", json!(2)),
        ],
    )
    .await;
    make(&app, "loose", json!({"disable_session": true})).await;
    make(
        &app,
        "bound",
        json!({"retention_policy": {"sessions": {"max_count": 9}}}),
    )
    .await;
    let ago = |days: u64| json!({"created_time": now() - days * DAY});
    let of = |days: u64, session: &str| json!({"created_time": now() - days * DAY, "session_id": session});
    put(
        &app,
        "loose",
        &[
            ("working", "loose-old", ago(4)),
            // In seconds, as some versions of OpenSearch wrote it.
            (
                "working",
                "loose-seconds",
                json!({"created_time": (now() - DAY) / 1000}),
            ),
            (
                "working",
                "loose-seconds-old",
                json!({"created_time": (now() - 4 * DAY) / 1000}),
            ),
            ("working", "loose-new", ago(2)),
        ],
    )
    .await;
    // The conversation belongs to another container in the same indices.
    put(
        &app,
        "elsewhere",
        &[("sessions", "shared", json!({"last_updated_time": now()}))],
    )
    .await;
    put(
        &app,
        "bound",
        &[
            ("working", "bound-lost", of(3, "lost")),
            ("working", "bound-shared", of(3, "shared")),
            ("working", "bound-stray", ago(3)),
            ("working", "bound-new", of(1, "lost")),
        ],
    )
    .await;
    let seen = json!({"doc": {"orphan_sweep_baseline_time": (now() - 3 * DAY).to_string()}});
    let path = "POST /.plugins-ml-am-memory-container/_update/bound?refresh=true";
    app.done(path, seen).await;
    let loose = dry_run(&app, "loose").await;
    assert_eq!(loose["policy_source"], "none");
    assert_eq!(
        loose["would_delete"]["working_memory"]["by_reason"]["ttl"], 2,
        "{loose}"
    );
    let bound = dry_run(&app, "bound").await;
    assert_eq!(
        bound["would_delete"]["working_memory"]["by_reason"]["orphan"], 2,
        "{bound}"
    );
    assert_eq!(bound["warnings"], json!([]));
    assert!(execute(&app).await.0);
    assert_eq!(
        left(&app, "working", 4).await,
        ["bound-new", "bound-shared", "loose-new", "loose-seconds"]
    );
}

#[rstest]
#[tokio::test]
async fn a_damaged_container_does_not_stop_the_others(#[future(awt)] app: App) {
    set(&app, &[("retention_enabled", json!(true))]).await;
    make(
        &app,
        "good",
        json!({"retention_policy": {"sessions": {"max_count": 1}}}),
    )
    .await;
    let bad = json!({"name": "x", "configuration": {"strategies": [{"type": "ZZ"}]}});
    let path = "PUT /.plugins-ml-am-memory-container/_doc/bad?refresh=true";
    assert_eq!(app.call(path, Some(bad)).await.0, 201);
    put(
        &app,
        "good",
        &[
            ("sessions", "a", json!({"last_updated_time": 1})),
            ("sessions", "b", json!({"last_updated_time": 2})),
        ],
    )
    .await;
    let (_, all) = app
        .call(&format!("POST {API}/_retention/_dry_run"), None)
        .await;
    assert_eq!(
        (&all["skipped_count"], &all["truncated"]),
        (&json!(1), &json!(false))
    );
    assert_eq!(all["results"][0]["container_id"], "good");
    assert!(execute(&app).await.0);
    assert_eq!(left(&app, "sessions", 1).await, ["b"]);
}

#[rstest]
#[tokio::test]
async fn nothing_runs_out_unless_it_is_turned_on(#[future(awt)] app: App) {
    make(&app, "a", json!({})).await;
    let rules = json!({"retention_policy": {"sessions": {"max_count": 1}}});
    let configuration = json!({"name": "b", "configuration": rules});
    for request in ["POST /_create", "PUT /a", "PUT /nope"] {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let request = format!("{method} {API}{path}");
        let (status, answer) = app.call(&request, Some(configuration.clone())).await;
        assert_eq!(status, 403, "{request}: {answer}");
        assert!(reason(&answer).starts_with("Cannot set retention_policy"));
    }
    assert_eq!(
        execute(&app).await,
        (false, "retention_disabled".to_owned())
    );
    let run = format!("POST {API}/_retention/_execute");
    assert_eq!(app.call(&run, Some(json!({}))).await.0, 400);
}

#[rstest]
#[case::as_many_as_it_looks_at(1000, false)]
#[case::one_more(1001, true)]
#[tokio::test]
async fn a_dry_run_of_many_containers(
    #[future(awt)] app: App,
    #[case] count: usize,
    #[case] is_cut: bool,
) {
    let mut lines = String::new();
    for n in 0..count {
        let id = json!({"index": {"_index": ".plugins-ml-am-memory-container", "_id": format!("c{n:04}")}});
        let container = json!({"name": "c", "configuration": {"index_prefix": "c"}});
        lines.extend([id, container].map(|line| format!("{line}\n")));
    }
    let sent = app.server.post("/_bulk?refresh=true").text(lines);
    let sent = sent.content_type("application/x-ndjson").await;
    assert_eq!(sent.status_code(), 200);
    let path = format!("POST {API}/_retention/_dry_run");
    let all = app.done(&path, json!({})).await;
    let results = all["results"].as_array().expect("results");
    assert_eq!(results.len(), 1000);
    assert_eq!(results[999]["container_id"], "c0999");
    assert_eq!(all["truncated"], is_cut);
    assert_eq!(all.get("warning").is_some(), is_cut);
}

#[rstest]
#[case::no_container("POST", "/nope/_retention/_dry_run", 404)]
#[case::with_a_parameter("POST", "/_retention/_execute?x=1", 400)]
#[case::only_posts("GET", "/_retention/_dry_run", 405)]
#[tokio::test]
async fn a_request_that_cannot_be(
    #[future(awt)] app: App,
    #[case] method: &str,
    #[case] path: &str,
    #[case] expected: u16,
) {
    let (status, answer) = app.call(&format!("{method} {API}{path}"), None).await;
    assert_eq!(status, expected, "{}", reason(&answer));
}
