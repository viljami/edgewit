//! Transforms in a cluster (ADR 0321): any node takes them, the manager runs them, and each reads what its user may.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const API: &str = "/_plugins/_transform";

/// Counts the notes of each owner in `people`, every second, one owner a page.
fn by_owner(target: &str) -> String {
    let transform = json!({
        "schedule": {"interval": {"period": 1, "unit": "Seconds", "start_time": 0}},
        "description": "notes by owner",
        "source_index": "people",
        "target_index": target,
        "page_size": 1,
        "continuous": true,
        "groups": [
            {"terms": {"source_field": "owner"}}, {"terms": {"source_field": "ssn"}},
        ],
    });
    json!({ "transform": transform }).to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transform_reads_and_writes_as_the_user_who_wrote_it() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    secured::people(&cluster, follower).await;

    // The admin's transform reads all six, and scotty's the three that scotty sees. Each has a number of its own.
    for (user, target, documents) in [("admin", "everybody", 6), ("scotty", "copies-some", 3)] {
        cluster.auth = Some(secured::login(user));
        let path = format!("{API}/{user}");
        let transform = by_owner(target);
        let (status, made) = cluster
            .call(follower, Method::PUT, &path, Some(&transform))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        // Every node knows how far it is.
        for at in 0..cluster.nodes.len() {
            let is_done = |found: &Value| {
                let metadata = &found[user]["transform_metadata"];
                metadata["stats"]["documents_indexed"] == documents
                    && metadata["continuous_stats"]["documents_behind"]["people"] == 0
            };
            cluster.wait(at, &format!("{path}/_explain"), is_done).await;
        }
        cluster.auth = Some(secured::login("admin"));
        let refresh = format!("/{target}/_refresh");
        cluster.call(follower, Method::POST, &refresh, None).await;
        let count = format!("/{target}/_count");
        let (_, found) = cluster.call(follower, Method::GET, &count, None).await;
        assert_eq!(found["count"], documents, "{found}");
    }

    // Three of the six are kirk's, who does not see their numbers: one bucket.
    cluster.auth = Some(secured::login("kirk"));
    let transform = by_owner("everybody");
    let preview = format!("{API}/_preview");
    let (status, shown) = cluster
        .call(follower, Method::POST, &preview, Some(&transform))
        .await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    let documents = json!([
        {"_doc_count": 3, "transform._doc_count": 3, "owner": "kirk", "ssn": null}
    ]);
    assert_eq!(shown["documents"], documents);

    // Kirk may not write the target, and uhura may not read the source.
    for (user, missing) in [
        ("kirk", "indices:data/write/index"),
        ("uhura", "indices:data/read/search"),
    ] {
        cluster.auth = Some(secured::login(user));
        let path = format!("{API}/{user}");
        let (status, answer) = cluster
            .call(follower, Method::PUT, &path, Some(&transform))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        assert!(answer.to_string().contains(missing), "{answer}");
    }
}
