//! Stores of features, and what is in them.

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Films, features};
use crate::{
    call::{call, ok},
    index::unique_name,
};

/// The type and reason of an error, and those of its cause.
fn why(error: &Value) -> Value {
    let of = |error: &Value| json!([error["type"], error["reason"]]);
    json!([of(&error["error"]), of(&error["error"]["caused_by"])])
}

#[tokio::test]
async fn a_store_is_made_once() {
    let name = unique_name("ltr");
    let (path, index) = (format!("/_ltr/{name}"), format!(".ltrstore_{name}"));
    let (status, answer) = call("GET", &path, None).await;
    assert_eq!((status.as_u16(), answer), (404, json!({"exists": false})));

    let made = ok("PUT", &path, None).await;
    assert_eq!(
        made,
        json!({"acknowledged": true, "shards_acknowledged": true, "index": index})
    );
    assert_eq!(ok("GET", &path, None).await, json!({"exists": true}));
    let (status, again) = call("PUT", &path, None).await;
    assert_eq!(
        (status.as_u16(), &again["error"]["type"]),
        (400, &json!("resource_already_exists_exception"))
    );
    let stores = read("/_ltr").await;
    assert_eq!(
        stores["stores"][&name],
        json!({"store": name, "index": index, "version": 2, "counts": {}})
    );
    let mapping = ok("GET", &format!("/{index}/_mapping"), None).await;
    insta::with_settings!({sort_maps => true}, {
        insta::assert_json_snapshot!("store_mapping", mapping[&index]);
    });

    assert_eq!(
        ok("DELETE", &path, None).await,
        json!({"acknowledged": true})
    );
    let (status, gone) = call("DELETE", &path, None).await;
    assert_eq!(
        (status.as_u16(), &gone["error"]["type"]),
        (404, &json!("index_not_found_exception"))
    );
}

#[rstest]
#[case::for_a_type(
    "PUT",
    "feature",
    "A featurestore name cannot be based on the words [feature], [featureset] and [model]"
)]
#[case::that_changes("POST", "ltr-store", "Updating a feature store is not yet supported.")]
#[tokio::test]
async fn a_store_is_refused(#[case] method: &str, #[case] name: &str, #[case] reason: &str) {
    let (status, answer) = call(method, &format!("/_ltr/{name}"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        why(&answer)[0],
        json!(["illegal_argument_exception", reason])
    );
}

#[tokio::test]
async fn elements_are_documents_of_the_store() {
    let films = Films::new().await;
    let path = films.path("/_feature/fresh");
    let feature = json!({"feature": {"template": {"match_all": {}}}}).to_string();

    let (status, made) = call("PUT", &path, Some(&feature)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(
        (&made["_id"], &made["result"], &made["forced_refresh"]),
        (&json!("feature-fresh"), &json!("created"), &json!(true))
    );
    let (status, again) = call("PUT", &path, Some(&feature)).await;
    assert_eq!(
        (status, &again["error"]["type"]),
        (
            StatusCode::CONFLICT,
            &json!("version_conflict_engine_exception")
        )
    );
    let listed = ok("GET", &films.path("/_feature?prefix=fre"), None).await;
    assert_eq!(
        listed["hits"]["hits"][0]["_id"], "feature-fresh",
        "{listed}"
    );
    let listed = ok("GET", &films.path("/_feature?prefix=zz"), None).await;
    assert_eq!(listed["hits"]["total"]["value"], 0, "{listed}");
    let listed = ok("GET", &films.path("/_featureset?size=0"), None).await;
    assert_eq!(listed["hits"]["total"]["value"], 1, "{listed}");
    assert_eq!(listed["hits"]["hits"], json!([]), "{listed}");
    let updated = ok("POST", &path, Some(&feature)).await;
    assert_eq!(
        (&updated["result"], &updated["_version"]),
        (&json!("updated"), &json!(2))
    );
    let read = ok("GET", &path, None).await;
    assert_eq!(
        read["_source"],
        json!({"name": "fresh", "type": "feature", "feature": {
            "name": "fresh", "params": [], "template_language": "mustache", "template": {"match_all": {}}
        }})
    );
    assert_eq!(ok("DELETE", &path, None).await["result"], "deleted");
    let (status, gone) = call("GET", &path, None).await;
    assert_eq!((status.as_u16(), &gone["found"]), (404, &json!(false)));

    films.delete().await;
}

#[tokio::test]
async fn a_set_takes_more_features() {
    let films = Films::new().await;
    for name in ["age-days", "age-years", "length"] {
        let body = json!({"feature": {"template": {"match_all": {}}}}).to_string();
        let path = films.path(&format!("/_feature/{name}"));
        call("PUT", &path, Some(&body)).await;
    }
    let add = async |of: &str, body: Option<&str>| {
        let path = films.path(&format!("/_featureset/words/_addfeatures{of}"));
        call("POST", &path, body).await
    };
    let (status, added) = add("/age*", None).await;
    assert_eq!(
        (status, &added["_version"]),
        (StatusCode::OK, &json!(2)),
        "{added}"
    );
    let one = json!({"features": [{"name": "own", "template": {"match_all": {}}}]}).to_string();
    assert_eq!(add("", Some(&one)).await.0, StatusCode::OK);
    assert_eq!(add("/*?merge=true", None).await.0, StatusCode::OK);
    let refusals = [
        add("/length", None).await,
        add("/zz", None).await,
        add("", None).await,
        add("/age*", Some(&one)).await,
    ];
    let set = ok("GET", &films.path("/_featureset/words"), None).await;
    let path = films.path("/_featureset/new/_addfeatures");
    let (status, _) = call("POST", &path, Some(&one)).await;
    films.delete().await;

    assert_eq!(status, StatusCode::CREATED);
    let mut names: Vec<&str> = set["_source"]["featureset"]["features"]
        .as_array()
        .expect("features")
        .iter()
        .filter_map(|feature| feature["name"].as_str())
        .collect();
    names[3..].sort_unstable();
    assert_eq!(
        names,
        [
            "title",
            "body",
            "both",
            "age-days",
            "age-years",
            "length",
            "own"
        ]
    );
    let reasons = refusals.map(|(status, answer)| (status.as_u16(), why(&answer)[0][1].clone()));
    assert_eq!(
        reasons,
        [
            "Feature [length] defined twice in this set: feature names must be unique in a set.",
            "The feature query [zz] returned no features",
            "features must be provided as a query for the feature store or in the body, none provided",
            "features must be provided as a query for the feature store or directly in the body not both",
        ]
        .map(|reason| (400, json!(reason)))
    );
}

#[tokio::test]
async fn a_model_keeps_the_features_of_a_version_of_the_set() {
    let films = Films::new().await;
    let linear = json!({"type": "model/linear", "definition": {"title": 1}});
    let (status, made) = films.model("m", &linear).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let refusals = [
        films.model("m", &linear).await,
        films
            .model("x", &json!({"type": "zz", "definition": {}}))
            .await,
        films
            .model(
                "x",
                &json!({"type": "model/linear", "definition": {"zz": 1}}),
            )
            .await,
    ];
    let body = json!({"model": {"name": "x", "model": linear}}).to_string();
    let path = films.path("/_featureset/words/_createmodel?version=2");
    let another = call("POST", &path, Some(&body)).await;
    let path = films.path("/_featureset/zz/_createmodel");
    let missing = call("POST", &path, Some(&body)).await;
    let model = ok("GET", &films.path("/_model/m"), None).await;
    films.delete().await;

    let kept = &model["_source"]["model"]["feature_set"]["features"];
    assert_eq!(kept.as_array().map(Vec::len), Some(3), "{model}");
    let refused = refusals.map(|(status, answer)| json!([status.as_u16(), why(&answer)]));
    insta::assert_json_snapshot!("models_refused", refused);
    assert_eq!(
        why(&another.1)[0][1],
        "Stored feature set [words] has version [1] but [2] was expected."
    );
    assert_eq!(
        why(&missing.1)[0][1],
        "Stored feature set [zz] does not exist"
    );
}

#[rstest]
#[case::nothing("", None, "Missing content or source param.")]
#[case::another_type(
    "", Some(json!({"featureset": {"features": []}})), "Excepted a [feature] but encountered [featureset]"
)]
#[case::no_store(
    "-none", Some(json!({"feature": {"template": {"match_all": {}}}})), "does not exist, please create it first."
)]
#[tokio::test]
async fn an_element_is_refused(
    #[case] store: &str,
    #[case] body: Option<Value>,
    #[case] reason: &str,
) {
    let films = Films::new().await;
    let path = format!("/_ltr/{}{store}/_feature/f", films.store);
    let body = body.map(|body| body.to_string());
    let (status, answer) = call("PUT", &path, body.as_deref()).await;
    films.delete().await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let why = why(&answer);
    let said = why[0][1].as_str().expect("a reason");
    assert!(said.ends_with(reason), "{said}");
}

#[tokio::test]
async fn an_element_is_tried_before_it_is_kept() {
    let films = Films::new().await;
    let trial = |params: Value| json!({"index": films.index, "params": params});
    let set = |params: Value| {
        json!({"featureset": {"features": features()}, "validation": trial(params)}).to_string()
    };
    let path = films.path("/_featureset/tried");
    let (status, refused) = call("PUT", &path, Some(&set(json!({"more": 1})))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(
        why(&refused)[0][1],
        "Cannot store element, validation failed."
    );
    let good = set(json!({"more": 1, "keywords": "rambo"}));
    let (status, made) = call("PUT", &path, Some(&good)).await;
    films.delete().await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
}

/// The answer to `GET path`. In OpenSearch the statistics fail while another test deletes a store.
async fn read(path: &str) -> Value {
    for _ in 0..50 {
        let (status, answer) = call("GET", path, None).await;
        if status == StatusCode::OK {
            return answer;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    ok("GET", path, None).await
}

#[tokio::test]
async fn numbers_and_caches_are_shown() {
    let films = Films::new().await;
    let stats = read("/_plugins/_ltr/stats").await;
    let some = read("/_plugins/_ltr/stats/stores,request_total_count").await;
    let index = format!(".ltrstore_{}", films.store);
    assert_eq!(
        ok("POST", &films.path("/_clearcache"), None).await,
        json!({"acknowledged": true})
    );
    let caches = ok("GET", "/_ltr/_cachestats", None).await;
    films.delete().await;
    let of_store = &stats["stores"][&index];
    assert_eq!(
        (
            &of_store["featureset_count"],
            &of_store["feature_count"],
            &of_store["model_count"]
        ),
        (&json!(1), &json!(3), &json!(0)),
        "{stats}"
    );
    let names = |value: &Value| -> Vec<String> {
        let mut names: Vec<String> = value.as_object().expect("fields").keys().cloned().collect();
        names.sort_unstable();
        names
    };
    let of_node = |answer: &Value| {
        names(
            answer["nodes"]
                .as_object()
                .and_then(|nodes| nodes.values().next())
                .expect("a node"),
        )
    };
    assert_eq!(
        names(&stats),
        ["_nodes", "cluster_name", "nodes", "status", "stores"]
    );
    assert_eq!(
        of_node(&stats),
        ["cache", "request_error_count", "request_total_count"]
    );
    assert_eq!(names(&some), ["_nodes", "cluster_name", "nodes", "stores"]);
    assert_eq!(of_node(&some), ["request_total_count"]);
    assert_eq!(
        names(&caches),
        ["_nodes", "all", "cluster_name", "nodes", "stores"]
    );
    assert_eq!(of_node(&caches), ["hostname", "name", "stats"]);
}
