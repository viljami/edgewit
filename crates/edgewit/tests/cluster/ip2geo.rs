//! Datasources in a cluster (ADR 0441): any node takes them, the manager reads the database, and every node uses it.

use axum::{Router, http::Uri, routing::get};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const API: &str = "/_plugins/geospatial/ip2geo/datasource";
const TABLE: &str = "network,country\n10.1.0.0/16,Home\n";

/// Serves a manifest at `/m` and an archive at `/d`, the file of which is not packed: the address of the manifest.
async fn files() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let host = format!("http://{}", listener.local_addr().expect("an address"));
    let manifest = json!({
        "url": format!("{host}/d"), "db_name": "t", "sha256_hash": "h",
        "updated_at_in_epoch_milli": 1, "provider": "test",
    });
    let size = u32::try_from(TABLE.len())
        .expect("a small file")
        .to_le_bytes();
    let head = [
        b"PK\x03\x04".as_slice(),
        &[0; 14],
        &size,
        &size,
        &[1, 0, 0, 0],
    ]
    .concat();
    let archive = [head.as_slice(), b"t", TABLE.as_bytes(), b"PK\x01\x02"].concat();
    let files = Router::new().fallback(get(move |uri: Uri| async move {
        if uri.path() == "/m" {
            manifest.to_string().into_bytes()
        } else {
            archive
        }
    }));
    tokio::spawn(async move { axum::serve(listener, files).await });
    format!("{host}/m")
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_knows_the_places_of_a_datasource() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    let networks =
        json!({"plugins.geospatial.ip2geo.datasource.endpoint.denylist": ["192.0.2.0/24"]});
    let settings = json!({"persistent": networks}).to_string();
    let ask = [
        ("/_cluster/settings", settings),
        (
            &format!("{API}/home"),
            json!({"endpoint": files().await}).to_string(),
        ),
        (
            "/_ingest/pipeline/home",
            json!({"processors": [{"ip2geo": {"field": "ip", "datasource": "home"}}]}).to_string(),
        ),
    ];
    for (path, body) in ask {
        let (status, answer) = cluster.call(follower, Method::PUT, path, Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {answer}");
    }
    let path = format!("{API}/home");
    let is_here = |found: &Value| found["datasources"][0]["state"] == "AVAILABLE";
    for at in 0..cluster.nodes.len() {
        cluster.wait(at, &path, is_here).await;
    }

    // Whoever writes needs no permission for the datasource.
    cluster.auth = Some(secured::login("uhura"));
    for at in 0..cluster.nodes.len() {
        let path = format!("/open-visits/_doc/{at}?pipeline=home");
        let body = r#"{"ip": "10.1.2.3"}"#;
        let (status, answer) = cluster.call(at, Method::PUT, &path, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let (status, answer) = cluster.call(follower, Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    cluster.auth = Some(secured::login("admin"));
    for at in 0..cluster.nodes.len() {
        let path = format!("/open-visits/_doc/{at}");
        let (_, found) = cluster.call(follower, Method::GET, &path, None).await;
        assert_eq!(
            found["_source"]["ip2geo"],
            json!({"country": "Home"}),
            "{found}"
        );
    }
}
