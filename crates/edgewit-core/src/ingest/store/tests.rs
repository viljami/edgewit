//! The stored pipelines.

use serde_json::json;

use super::{FILE, Pipelines};
use crate::{
    error::ErrorKind,
    ingest::{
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
