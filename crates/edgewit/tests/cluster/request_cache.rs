//! What a request says about keeping what is found goes to every node with a shard (ADR 0466).

use http::Method;

use super::Cluster;

const BODY: &str =
    r#"{"settings": {"number_of_shards": 6, "number_of_replicas": 0, "refresh_interval": "-1"}}"#;

#[tokio::test(flavor = "multi_thread")]
async fn the_shards_of_every_node_do_as_the_request_says() {
    let cluster = Cluster::start().await;
    let at = cluster.follower().await;
    let (status, _) = cluster.call(at, Method::PUT, "/logs", Some(BODY)).await;
    assert_eq!(status, 200);
    let counts = async || {
        let answer = cluster.get(at, "/logs/_stats/request_cache").await;
        let of = &answer["_all"]["total"]["request_cache"];
        ["hit_count", "miss_count"].map(|name| of[name].as_u64().unwrap())
    };
    let sorted = r#"{"size": 1, "sort": ["_doc"]}"#;
    for (path, body, expected) in [
        ("/logs/_search", sorted, [0, 0]),
        (
            "/logs/_search?request_cache=false",
            r#"{"size": 0}"#,
            [0, 0],
        ),
        ("/logs/_search?request_cache=true", sorted, [6, 6]),
        ("/logs/_search", r#"{"size": 0}"#, [12, 12]),
        ("/logs/_count", "{}", [18, 18]),
    ] {
        for _ in 0..2 {
            let (status, answer) = cluster.call(at, Method::POST, path, Some(body)).await;
            assert_eq!(status, 200, "{path}: {answer}");
        }
        assert_eq!(counts().await, expected, "{path} {body}");
    }

    let (status, _) = cluster
        .call(at, Method::POST, "/logs/_cache/clear?request=true", None)
        .await;
    assert_eq!(status, 200);
    let answer = cluster.get(at, "/logs/_stats/request_cache").await;
    let bytes = &answer["_all"]["total"]["request_cache"]["memory_size_in_bytes"];
    assert_eq!(*bytes, 0);
}
