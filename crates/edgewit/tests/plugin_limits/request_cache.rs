//! `indices.requests.cache.enabled` and `indices.requests.cache.maximum_cacheable_size` (ADR 0466).

use serde_json::{Value, json};

use crate::{App, alone};

/// The hits and misses after the same search, for `size` hits, was sent twice more.
async fn counts(app: &App, size: u64) -> [Value; 2] {
    let body = json!({"size": size, "sort": ["_doc"]});
    for _ in 0..2 {
        app.ok("POST /logs/_search", Some(body.clone())).await;
    }
    let stats = app.ok("GET /logs/_stats/request_cache", None).await;
    let of = &stats["_all"]["total"]["request_cache"];
    ["hit_count", "miss_count"].map(|name| of[name].clone())
}

#[tokio::test]
async fn a_cluster_says_what_is_kept() {
    let app = alone(json!({"indices.requests.cache.maximum_cacheable_size": 3})).await;
    let one = json!({"settings": {"number_of_shards": 1}});
    app.ok("PUT /logs", Some(one)).await;
    assert_eq!(counts(&app, 3).await, [1, 1]);
    assert_eq!(counts(&app, 4).await, [1, 1]);

    // A cache that is turned off forgets, and keeps nothing.
    app.set(json!({"indices.requests.cache.enabled": false}))
        .await;
    assert_eq!(counts(&app, 0).await, [1, 1]);
    app.set(json!({"indices.requests.cache.enabled": null}))
        .await;
    assert_eq!(counts(&app, 3).await, [2, 2]);
}
