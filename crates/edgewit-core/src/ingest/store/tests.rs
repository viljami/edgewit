//! The stored pipelines.

use serde_json::{Value, json};

use super::{FILE, Pipelines};
use crate::{
    error::ErrorKind,
    ingest::{
        counts::Ended,
        geo,
        processor::{Env, Flow, tests::document},
    },
};

#[test]
fn pipelines_are_kept_on_disk_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = Pipelines::new(dir.path());
    store
        .put(
            "logs",
            json!({"description": "d", "processors": [{"set": {"field": "a", "value": 1}}]}),
        )
        .unwrap();
    store.put("other", json!({"processors": []})).unwrap();

    let again = Pipelines::new(dir.path());
    let found = again.get(Some("lo*")).unwrap();
    assert_eq!(
        found,
        [(
            "logs".to_owned(),
            json!({"description": "d", "processors": [{"set": {"field": "a", "value": 1}}]})
        )]
    );
    assert!(again.pipeline("other").unwrap().is_some());
    assert!(again.get(Some("nope")).unwrap().is_empty());
}

#[test]
fn a_refused_body_is_not_stored_and_delete_needs_a_match() {
    let store = Pipelines::default();
    assert!(
        store
            .put("bad", json!({"processors": [{"nope": {}}]}))
            .is_err()
    );
    assert!(store.get(None).unwrap().is_empty());
    store.put("a1", json!({"processors": []})).unwrap();
    store.put("a2", json!({"processors": []})).unwrap();
    assert_eq!(
        store.delete("nope").unwrap_err().reason,
        "pipeline [nope] is missing"
    );
    store.delete("a*").unwrap();
    assert!(store.get(None).unwrap().is_empty());
}

/// As in OpenSearch: the pipeline is still there, says why it cannot run, and runs once its database is back.
#[test]
fn a_pipeline_whose_database_is_gone_stays_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let databases = dir.path().join(geo::DIR);
    std::fs::create_dir(&databases).unwrap();
    geo::tests::write(&databases);
    let body =
        json!({"processors": [{"geoip": {"field": "a", "database_file": "Test-City.mmdb"}}]});
    let store = Pipelines::new(dir.path());
    store.put("where", body.clone()).unwrap();
    let run = |store: &Pipelines| {
        let pipeline = store.pipeline("where").unwrap().unwrap();
        let mut env = Env::new(&|_| None);
        pipeline.run("where", &mut document(&json!({"a": "8.8.8.8"})), &mut env)
    };
    assert_eq!(run(&store), Ok(Flow::Continue));

    let elsewhere = dir.path().join("elsewhere");
    std::fs::rename(&databases, &elsewhere).unwrap();
    let store = Pipelines::new(dir.path());
    let refused = run(&store).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::IllegalStateException);
    assert_eq!(
        refused.reason,
        "pipeline with id [where] could not be loaded, caused by [OpenSearchParseException[[database_file] database \
         file [Test-City.mmdb] doesn't exist]]"
    );
    // A change to another one keeps it.
    store.put("other", json!({"processors": []})).unwrap();
    let store = Pipelines::new(dir.path()).with_databases(&elsewhere);
    assert_eq!(
        store.get(Some("where")).unwrap(),
        [("where".to_owned(), body)]
    );
    assert_eq!(run(&store), Ok(Flow::Continue));
}

#[test]
fn pipelines_that_cannot_be_read_are_an_error_and_not_none() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(FILE)).unwrap();
    let store = Pipelines::new(dir.path());

    let refused = store.pipeline("logs").unwrap_err();

    assert_eq!(refused.kind, ErrorKind::IoException);
}

/// Another node changed them, and this one wrote the file it received.
#[test]
fn a_reload_reads_the_file_again() {
    let dir = tempfile::tempdir().unwrap();
    let store = Pipelines::new(dir.path());
    assert!(store.pipeline("logs").unwrap().is_none());
    let other = Pipelines::new(dir.path());
    other.put("logs", json!({"processors": []})).unwrap();
    assert!(store.pipeline("logs").unwrap().is_none());

    store.reload();

    assert!(store.pipeline("logs").unwrap().is_some());
}

/// How often the pipeline `a` of `store` ran, and each of its processors, as `kind:times`.
fn counted(store: &Pipelines) -> String {
    let stats = store.stats().unwrap();
    let pipeline = &stats["pipelines"]["a"];
    let mut shown = vec![pipeline["count"].to_string()];
    for processor in pipeline["processors"].as_array().unwrap() {
        for one in processor.as_object().unwrap().values() {
            let kind = one["type"].as_str().unwrap();
            shown.push(format!("{kind}:{}", one["stats"]["count"]));
        }
    }
    shown.join(" ")
}

/// Runs the pipeline `a` once, and counts what ran.
fn run_counted(store: &Pipelines) {
    let pipeline = store.pipeline("a").unwrap().unwrap();
    let mut doc = document(&json!({}));
    let mut ended = Vec::new();
    let mut env = Env {
        ended: Some(&mut ended),
        ..Env::new(&|_| None)
    };
    pipeline.run("a", &mut doc, &mut env).unwrap();
    ended.into_iter().for_each(Ended::count);
}

#[test]
fn counts_go_on_after_a_reload_and_a_change_that_keeps_the_processors() {
    let dir = tempfile::tempdir().unwrap();
    let store = Pipelines::new(dir.path());
    let set = |field: &str| json!({"set": {"field": field, "value": 1}});
    let sometimes = json!({"set": {"field": "x", "value": 1, "if": "true"}});
    let put = |processors: Value| store.put("a", json!({"processors": processors})).unwrap();

    put(json!([set("b"), set("c")]));
    run_counted(&store);
    assert_eq!(counted(&store), "1 set:1 set:1");
    store.reload();
    // Another change of the cluster before the pipelines were asked for.
    store.reload();
    assert_eq!(counted(&store), "1 set:1 set:1");
    run_counted(&store);
    put(json!([set("d"), sometimes]));
    assert_eq!(counted(&store), "2 set:2 conditional:0");
    run_counted(&store);
    put(json!([set("d")]));
    assert_eq!(counted(&store), "3 set:0");

    store.delete("a").unwrap();
    put(json!([set("d")]));
    assert_eq!(counted(&store), "0 set:0");
}
