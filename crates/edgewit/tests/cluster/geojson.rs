//! Uploads of maps in a cluster (ADR 0440): each node takes them, with the rights of who uploads, and tells of all.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const PATH: &str = "/_plugins/geospatial/geojson/_upload";

fn body(index: &str, id: &str) -> String {
    let geometry = json!({"type": "Point", "coordinates": [1, 2]});
    let feature = json!({"type": "Feature", "id": id, "geometry": geometry});
    json!({"index": index, "type": "geo_shape", "data": [feature]}).to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_user_uploads_where_they_may_write() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    cluster.auth = Some(secured::login("uhura"));
    for (at, id) in ["a", "b"].into_iter().enumerate() {
        let map = body("open-map", id);
        let (status, answer) = cluster.call(at, Method::PUT, PATH, Some(&map)).await;
        assert_eq!(
            (status, &answer["success"]),
            (StatusCode::OK, &json!(1)),
            "{answer}"
        );
    }
    let closed = body("closed-map", "a");
    let (status, answer) = cluster.call(0, Method::PUT, PATH, Some(&closed)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    let (status, _) = cluster
        .call(0, Method::PUT, PATH, Some(&body("inbox", "a")))
        .await;
    assert_eq!(status, StatusCode::OK);

    cluster.auth = Some(secured::login("kirk"));
    let (status, _) = cluster
        .call(0, Method::PUT, PATH, Some(&body("open-map", "c")))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    cluster.auth = Some(secured::login("admin"));
    let path = "/_plugins/geospatial/_upload/stats";
    for at in 0..cluster.nodes.len() {
        let (status, told) = cluster.call(at, Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "{told}");
        assert_eq!(told["total"]["upload"], 3);
        let nodes = told["metrics"].as_array().unwrap().iter();
        let mut nodes: Vec<&Value> = nodes.map(|metric| &metric["node_id"]).collect();
        nodes.dedup();
        assert_eq!(nodes.len(), 2, "{told}");
        assert_eq!(told.as_object().unwrap().len(), 2);
    }
}
