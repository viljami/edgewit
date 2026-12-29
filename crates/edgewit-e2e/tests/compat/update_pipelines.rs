//! The ingest pipelines of updates, as OpenSearch 3.10.1 runs them: `_update` on the whole document that it leaves, an
//! `update` of a `_bulk` on what it inserts, and `_update_by_query` on each match.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, unique_name},
};

/// An index whose document `1` is `{"a":1}`, with pipelines: `mark` sets `p` to the index and id, `last` sets `f`, `drop`
/// drops and `fail` fails.
struct Index {
    name: String,
}

impl Index {
    /// With `default` and `last` as its default and final pipelines.
    async fn new(default: Option<&str>, last: Option<&str>) -> Self {
        let index = Self {
            name: unique_name("update-pipelines"),
        };
        let pipelines = [
            (
                "mark",
                json!({"set": {"field": "p", "value": "{{_index}}/{{_id}}"}}),
            ),
            ("last", json!({"set": {"field": "f", "value": "yes"}})),
            ("drop", json!({"drop": {}})),
            ("fail", json!({"fail": {"message": "no way"}})),
        ];
        for (name, processor) in pipelines {
            let body = json!({"processors": [processor]}).to_string();
            let path = format!("/_ingest/pipeline/{}", index.pipeline(name));
            ok("PUT", &path, Some(&body)).await;
        }
        let name = &index.name;
        let settings = json!({"settings": {"number_of_replicas": 0, "number_of_shards": 1}});
        ok("PUT", &format!("/{name}"), Some(&settings.to_string())).await;
        let bulk = "{\"index\":{\"_id\":\"1\"}}\n{\"a\":1}\n";
        ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(bulk)).await;
        let named = |name: Option<&str>| name.map(|name| index.pipeline(name));
        let settings = json!({
            "index.default_pipeline": named(default), "index.final_pipeline": named(last),
        });
        let path = format!("/{name}/_settings");
        ok("PUT", &path, Some(&settings.to_string())).await;
        index
    }

    fn pipeline(&self, name: &str) -> String {
        format!("{}-{name}", self.name)
    }

    /// The source of document `id`, with `INDEX` for the name of the index.
    async fn source(&self, id: &str) -> Value {
        let (_, found) = call("GET", &format!("/{}/_doc/{id}", self.name), None).await;
        let source = found["_source"].to_string();
        serde_json::from_str(&source.replace(&self.name, "INDEX")).unwrap()
    }

    async fn delete(self) {
        delete_index_quietly(&self.name).await;
        for name in ["mark", "last", "drop", "fail"] {
            let path = format!("/_ingest/pipeline/{}", self.pipeline(name));
            ok("DELETE", &path, None).await;
        }
    }
}

#[rstest]
#[case::merged(json!({"doc": {"b": 2}}), "1", "updated", json!({"a": 1, "b": 2}), json!({"a": 1, "b": 2, "p": "INDEX/1", "f": "yes"}))]
#[case::nothing_new(json!({"doc": {"a": 1}}), "1", "noop", json!({"a": 1}), json!({"a": 1}))]
#[case::written_anyway(
    json!({"doc": {"a": 1}, "detect_noop": false}), "1", "updated", json!({"a": 1}), json!({"a": 1, "p": "INDEX/1", "f": "yes"})
)]
#[case::upsert(json!({"doc": {"b": 2}, "upsert": {"u": 1}}), "2", "created", json!({"u": 1}), json!({"u": 1, "p": "INDEX/2", "f": "yes"}))]
#[case::doc_as_upsert(
    json!({"doc": {"b": 2}, "doc_as_upsert": true}), "2", "created", json!({"b": 2}), json!({"b": 2, "p": "INDEX/2", "f": "yes"})
)]
#[tokio::test]
async fn an_update_goes_through_the_pipelines_whole(
    #[case] body: Value,
    #[case] id: &str,
    #[case] result: &str,
    #[case] shown: Value,
    #[case] stored: Value,
) {
    let index = Index::new(Some("mark"), Some("last")).await;

    let path = format!("/{}/_update/{id}?_source=true", index.name);
    let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
    let source = index.source(id).await;

    index.delete().await;
    assert_eq!(answer["result"], result, "{answer}");
    // What it shows is the document before the pipelines.
    assert_eq!(answer["get"]["_source"], shown);
    assert_eq!(source, stored);
}

#[tokio::test]
async fn an_update_whose_pipeline_fails_changes_nothing() {
    let index = Index::new(Some("fail"), None).await;

    let path = format!("/{}/_update/1", index.name);
    let error = refused("POST", &path, Some(r#"{"doc":{"b":2}}"#)).await;
    let source = index.source("1").await;

    index.delete().await;
    let why = (500, "fail_processor_exception".into(), "no way".into());
    assert_eq!(error, why);
    assert_eq!(source, json!({"a": 1}));
}

/// What `update` of a `_bulk` gives its pipelines is the document that it may insert, which has no id yet.
#[rstest]
#[case::doc("1", json!({"doc": {"b": 2}}), json!({"a": 1, "b": 2}))]
#[case::upsert_of_a_new_one("2", json!({"doc": {"b": 2}, "upsert": {"u": 1}}), json!({"u": 1, "p": "INDEX/", "f": "yes"}))]
#[case::upsert_of_an_old_one("1", json!({"doc": {"b": 2}, "upsert": {"u": 1}}), json!({"a": 1, "b": 2}))]
#[case::doc_as_upsert_of_a_new_one("2", json!({"doc": {"b": 2}, "doc_as_upsert": true}), json!({"b": 2, "p": "INDEX/", "f": "yes"}))]
#[case::doc_as_upsert_of_an_old_one(
    "1", json!({"doc": {"b": 2}, "doc_as_upsert": true}), json!({"a": 1, "b": 2, "p": "INDEX/", "f": "yes"})
)]
#[tokio::test]
async fn an_update_in_a_bulk_goes_through_the_pipelines_as_what_it_inserts(
    #[case] id: &str,
    #[case] body: Value,
    #[case] stored: Value,
) {
    let index = Index::new(Some("mark"), Some("last")).await;

    let action = json!({"update": {"_id": id}});
    let path = format!("/{}/_bulk", index.name);
    let answer = ok("POST", &path, Some(&format!("{action}\n{body}\n"))).await;
    let source = index.source(id).await;

    index.delete().await;
    assert_eq!(answer["errors"], false, "{answer}");
    assert_eq!(answer["items"][0]["update"]["_id"], id);
    assert_eq!(source, stored);
}

/// A pipeline that the request or the action names is for the `upsert`, and not for a `doc`.
#[rstest]
#[case::of_the_request("?pipeline=NAMED", json!({"update": {"_id": "2"}}))]
#[case::of_the_action("", json!({"update": {"_id": "2", "pipeline": "NAMED"}}))]
#[tokio::test]
async fn an_update_in_a_bulk_names_a_pipeline_for_its_upsert(
    #[case] query: &str,
    #[case] action: Value,
    #[values("upsert", "doc_as_upsert")] kind: &str,
) {
    let index = Index::new(Some("mark"), None).await;

    let named = index.pipeline("last");
    let (body, stored) = if kind == "upsert" {
        let body = json!({"doc": {"b": 2}, "upsert": {"u": 1}});
        (body, json!({"u": 1, "f": "yes"}))
    } else {
        let body = json!({"doc": {"b": 2}, "doc_as_upsert": true});
        (body, json!({"b": 2, "p": "INDEX/"}))
    };
    let path = format!("/{}/_bulk{}", index.name, query.replace("NAMED", &named));
    let bulk = format!("{action}\n{body}\n").replace("NAMED", &named);
    let answer = ok("POST", &path, Some(&bulk)).await;
    let source = index.source("2").await;

    index.delete().await;
    assert_eq!(answer["errors"], false, "{answer}");
    assert_eq!(source, stored);
}

#[rstest]
#[case::dropped("drop", false, json!({
    "index": {
        "_index": "INDEX", "_id": "auto-generated", "_version": -3, "result": "noop", "status": 200,
        "_shards": {"total": 0, "successful": 0, "failed": 0},
    }
}))]
#[case::failed("fail", true, json!({
    "index": {
        "_index": "INDEX", "_id": null, "status": 500,
        "error": {"type": "fail_processor_exception", "reason": "no way"},
    }
}))]
#[tokio::test]
async fn an_update_in_a_bulk_that_a_pipeline_ends_is_answered_as_an_index(
    #[case] pipeline: &str,
    #[case] errors: bool,
    #[case] item: Value,
) {
    let index = Index::new(Some(pipeline), None).await;

    let bulk = "{\"update\":{\"_id\":\"1\"}}\n{\"doc\":{\"b\":2},\"doc_as_upsert\":true}\n";
    let answer = ok("POST", &format!("/{}/_bulk", index.name), Some(bulk)).await;
    let source = index.source("1").await;

    let named = answer["items"].to_string().replace(&index.name, "INDEX");
    index.delete().await;
    assert_eq!(answer["errors"], errors, "{answer}");
    assert_eq!(
        serde_json::from_str::<Value>(&named).unwrap(),
        json!([item])
    );
    assert_eq!(source, json!({"a": 1}));
}

#[rstest]
#[case::those_of_the_index(None, json!({"a": 1, "p": "INDEX/1", "f": "yes"}))]
#[case::another_first(Some("last"), json!({"a": 1, "f": "yes"}))]
#[case::only_the_final_one(Some("_none"), json!({"a": 1, "f": "yes"}))]
#[case::dropped(Some("drop"), json!({"a": 1}))]
#[tokio::test]
async fn an_update_by_query_goes_through_the_pipelines(
    #[case] pipeline: Option<&str>,
    #[case] stored: Value,
) {
    let index = Index::new(Some("mark"), Some("last")).await;

    let given = pipeline.map(|name| match name {
        "_none" => "&pipeline=_none".to_owned(),
        name => format!("&pipeline={}", index.pipeline(name)),
    });
    let given = given.unwrap_or_default();
    let path = format!("/{}/_update_by_query?refresh=true{given}", index.name);
    let answer = ok("POST", &path, None).await;
    let source = index.source("1").await;

    index.delete().await;
    // Also one that a pipeline drops counts as updated.
    assert_eq!(
        (&answer["total"], &answer["updated"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(answer["failures"], json!([]));
    assert_eq!(source, stored);
}

#[rstest]
#[case::failed("fail", 500, json!({"type": "fail_processor_exception", "reason": "no way"}))]
#[case::unknown("nope", 400, json!({"type": "illegal_argument_exception", "reason": "pipeline with id [INDEX-nope] does not exist"}))]
#[tokio::test]
async fn a_pipeline_that_fails_stops_an_update_by_query(
    #[case] pipeline: &str,
    #[case] status: u16,
    #[case] cause: Value,
) {
    let index = Index::new(None, None).await;

    let pipeline = index.pipeline(pipeline);
    let name = &index.name;
    let path = format!("/{name}/_update_by_query?conflicts=proceed&pipeline={pipeline}");
    let (answered, answer) = call("POST", &path, None).await;
    let failures = answer["failures"].to_string().replace(name, "INDEX");

    index.delete().await;
    assert_eq!(answered.as_u16(), status, "{answer}");
    assert_eq!(
        (&answer["total"], &answer["updated"]),
        (&json!(1), &json!(0))
    );
    assert_eq!(
        serde_json::from_str::<Value>(&failures).unwrap(),
        json!([{"index": "INDEX", "id": "1", "cause": cause, "status": status}])
    );
}

#[tokio::test]
async fn a_delete_by_query_takes_no_pipeline() {
    let name = unique_name("delete-pipeline");
    let path = format!("/{name}/_delete_by_query?pipeline=x");
    let body = r#"{"query":{"match_all":{}}}"#;
    let (status, kind, reason) = refused("POST", &path, Some(body)).await;
    assert_eq!((status, kind.as_str()), (400, "illegal_argument_exception"));
    // OpenSearch asks whether `search_pipeline` was meant, which Edgewit does not take here.
    let why = "contains unrecognized parameter: [pipeline]";
    let why = format!("request [/{name}/_delete_by_query] {why}");
    assert!(reason.starts_with(&why), "{reason}");
}
