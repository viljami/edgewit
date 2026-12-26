//! Learning to rank in a cluster (ADR 0347): every node reads the one store, and a user may rank with a model without
//! reading the store.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

#[tokio::test(flavor = "multi_thread")]
async fn any_node_ranks_with_a_model_that_the_user_may_not_read() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    secured::people(&cluster, follower).await;
    let (status, made) = cluster.call(follower, Method::PUT, "/_ltr", None).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let is_odd =
        json!({"constant_score": {"filter": {"term": {"owner": "{{owner}}"}}, "boost": 2}});
    let feature = json!({"name": "owner", "params": ["owner"], "template": is_odd});
    let model = json!({"model": {
        "feature_set": {"name": "s", "features": [feature]},
        "model": {"type": "model/linear", "definition": {"owner": 1.5}}
    }});
    let model = model.to_string();
    let path = "/_ltr/_model/m";
    let (status, made) = cluster
        .call(follower, Method::PUT, path, Some(&model))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");

    cluster.auth = Some(secured::login("kirk"));
    let search =
        json!({"query": {"sltr": {"model": "m", "params": {"owner": "kirk"}}}}).to_string();
    for at in 0..cluster.nodes.len() {
        let (status, found) = cluster
            .call(at, Method::POST, "/people/_search", Some(&search))
            .await;
        assert_eq!(status, StatusCode::OK, "{found}");
        let hits = found["hits"]["hits"].as_array().expect("hits");
        let scores: Vec<&Value> = hits.iter().map(|hit| &hit["_score"]).collect();
        assert_eq!(scores, vec![&json!(3.0); 3], "{found}");
    }
    for (method, path) in [
        (Method::GET, path),
        (Method::DELETE, path),
        (Method::DELETE, "/_ltr"),
        (Method::PUT, "/_ltr/own"),
    ] {
        let (status, refused) = cluster.call(follower, method, path, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {refused}");
    }
}
