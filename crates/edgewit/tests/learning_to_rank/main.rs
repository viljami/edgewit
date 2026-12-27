//! `_ltr` and `sltr` (ADR 0347) on a node. The compat tests compare the same with OpenSearch.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use setup::{App, app, from};

mod sets;
mod setup;

fn sltr(more: &Value) -> Value {
    let mut query = json!({"params": {"much": 3}});
    let more = more.as_object().expect("fields").clone();
    query.as_object_mut().expect("a query").extend(more);
    json!({"query": {"sltr": query}})
}

/// The scores of the films 0, 1 and 2.
fn scores(found: &Value) -> Vec<f64> {
    let hits = found["hits"]["hits"].as_array().expect("hits");
    let mut hits: Vec<_> = hits
        .iter()
        .map(|hit| {
            (
                hit["_id"].as_str(),
                hit["_score"].as_f64().expect("a score"),
            )
        })
        .collect();
    hits.sort_by_key(|(id, _)| *id);
    hits.into_iter().map(|(_, score)| score).collect()
}

#[rstest]
#[tokio::test]
async fn a_search_ranks_by_what_the_store_has(#[future(awt)] app: App) {
    let (status, made) = app.model(&json!({}), "?version=1").await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let by_set = sltr(&json!({"featureset": "s"}));
    let by_model = sltr(&json!({"model": "m"}));
    let found = app.ok("POST /films/_search", Some(by_set)).await;
    assert_eq!(scores(&found), [0.0, 2.0, 5.0]);
    let found = app.ok("POST /films/_search", Some(by_model.clone())).await;
    assert_eq!(scores(&found), [0.0, 2.0, 32.0]);
    let counted = app.ok("POST /films/_count", Some(by_model)).await;
    assert_eq!(counted["count"], 3);
}

#[rstest]
#[case::model(json!({"model": "zork"}), "Unknown model [zork]")]
#[case::set(json!({"featureset": "zork"}), "Unknown featureset [zork]")]
#[case::store(json!({"model": "m", "store": "zork"}), "no such index [.ltrstore_zork]")]
#[tokio::test]
async fn a_search_for_what_no_store_has_fails(
    #[future(awt)] app: App,
    #[case] query: Value,
    #[case] reason: &str,
) {
    let search = Some(sltr(&query));
    let (status, answer) = app.call("POST /films/_search", search).await;
    assert!(!status.is_success(), "{answer}");
    assert!(answer.to_string().contains(reason), "{answer}");
}

#[rstest]
#[tokio::test]
async fn the_queries_of_a_node_are_counted(#[future(awt)] app: App) {
    for name in ["s", "s", "zork"] {
        let search = sltr(&json!({"featureset": name}));
        app.call("POST /films/_search", Some(search)).await;
    }
    let stats = app.ok("GET /_plugins/_ltr/stats", None).await;
    let node = stats["nodes"]
        .as_object()
        .and_then(|nodes| nodes.values().next());
    let node = node.expect("a node");
    assert_eq!(
        (&node["request_total_count"], &node["request_error_count"]),
        (&json!(3), &json!(1))
    );
    assert_eq!(
        stats["stores"],
        json!({".ltrstore": {"model_count": 0, "featureset_count": 1, "feature_count": 2, "status": "green"}})
    );
    assert_eq!(stats["status"], "green");
    let (status, _) = app.call("GET /_plugins/_ltr/stats/zork", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[rstest]
#[tokio::test]
async fn a_store_is_made_and_removed(#[future(awt)] app: App) {
    let made = app.ok("PUT /_ltr/films", None).await;
    assert_eq!(made["index"], ".ltrstore_films");
    let stores = app.ok("GET /_ltr", None).await;
    let of = |name: &str, index: &str, counts: Value| json!({"store": name, "index": index, "version": 2, "counts": counts});
    assert_eq!(
        stores["stores"],
        json!({
            "_default_": of("_default_", ".ltrstore", json!({"feature": 1, "featureset": 1})),
            "films": of("films", ".ltrstore_films", json!({}))
        })
    );
    assert_eq!(
        app.ok("GET /_ltr/films", None).await,
        json!({"exists": true})
    );
    app.ok("DELETE /_ltr/films", None).await;
    let gone = app.call("GET /_ltr/films", None).await;
    assert_eq!(gone, (StatusCode::NOT_FOUND, json!({"exists": false})));
    let (status, _) = app.call("DELETE /_ltr/films", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[rstest]
#[case::kind(
    "PUT /_ltr/feature",
    400,
    "A featurestore name cannot be based on the words"
)]
#[case::many("DELETE /_ltr/a,b", 400, "")]
#[case::all("DELETE /_ltr/*", 400, "")]
#[case::update(
    "POST /_ltr/films",
    400,
    "Updating a feature store is not yet supported."
)]
#[case::patch("PATCH /_ltr", 405, "")]
#[case::clear("GET /_ltr/_clearcache", 405, "")]
#[case::caches("POST /_ltr/_cachestats", 405, "")]
#[case::type_of_elements("GET /_ltr/_zork", 400, "")]
#[case::list("PUT /_ltr/_feature", 405, "")]
#[case::element("PATCH /_ltr/_feature/one", 405, "")]
#[case::add("GET /_ltr/_featureset/s/_addfeatures", 405, "")]
#[case::add_to_a_model("POST /_ltr/_model/s/_addfeatures", 400, "")]
#[case::plugin("GET /_plugins/_ltr/zork", 400, "")]
#[case::param("GET /_ltr?zork=1", 400, "")]
#[case::name("PUT /_ltr/_feature/zork", 400, "failed to parse field [feature]")]
#[case::type_of_body(
    "PUT /_ltr/_featureset/one",
    400,
    "Excepted a [featureset] but encountered [feature]"
)]
#[case::no_store(
    "PUT /_ltr/zork/_feature/one",
    400,
    ".ltrstore_zork] does not exist, please create it first."
)]
#[tokio::test]
async fn another_request_is_refused(
    #[future(awt)] app: App,
    #[case] request: &str,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let one = json!({"feature": {"name": "one", "template": from(1, &json!(1))}});
    let refused = app.refused(request, Some(one)).await;
    assert_eq!(refused.0, status, "{}", refused.1);
    assert!(refused.1.contains(reason), "{}", refused.1);
}

#[rstest]
#[tokio::test]
async fn an_element_is_written_once_and_replaced_on_request(#[future(awt)] app: App) {
    let one = || Some(json!({"feature": {"template": from(1, &json!(7))}}));
    let (status, _) = app.call("PUT /_ltr/_feature/one", one()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let replaced = app.ok("POST /_ltr/_feature/one", one()).await;
    assert_eq!(replaced["_version"], 2);
    let read = app.ok("GET /_ltr/_feature/one", None).await;
    assert_eq!(read["_source"]["feature"]["template"], from(1, &json!(7)));

    let listed = app.ok("GET /_ltr/_feature?prefix=on&size=5", None).await;
    assert_eq!(listed["hits"]["hits"][0]["_id"], "feature-one");
    let none = app.ok("GET /_ltr/_feature?from=1", None).await;
    assert_eq!(none["hits"]["hits"], json!([]));

    let removed = app.ok("DELETE /_ltr/_feature/one", None).await;
    assert_eq!(removed["result"], "deleted");
    let (status, _) = app.call("GET /_ltr/_feature/one", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[rstest]
#[tokio::test]
async fn there_is_nothing_in_the_caches(#[future(awt)] app: App) {
    let cleared = app.ok("POST /_ltr/_clearcache", None).await;
    assert_eq!(cleared, json!({"acknowledged": true}));
    let caches = app.ok("GET /_ltr/_cachestats", None).await;
    let none = json!({"ram": 0, "count": 0});
    assert_eq!(
        caches["all"],
        json!({"total": none, "features": none, "featuresets": none, "models": none})
    );
}
