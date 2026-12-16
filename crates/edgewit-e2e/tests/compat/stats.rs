//! `_stats`, as OpenSearch 3.10.1 answers it: document counts, store size and operation counters per index, and the
//! errors for an unknown metric or index.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/stats/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

fn keys(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    keys
}

#[tokio::test]
async fn stats_report_documents_store_and_operations_per_index() {
    let name = unique_name("stats");
    let mapping = json!({"mappings": {"properties": {"x": {"type": "long"}}}});
    assert_eq!(
        put_index(&name, Some(&mapping)).await.status(),
        StatusCode::OK
    );
    for id in 1..=3 {
        let (status, _) = call(
            "PUT",
            &format!("/{name}/_doc/{id}?refresh=true"),
            Some(r#"{"x":1}"#),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    ok("POST", &format!("/{name}/_search"), Some("{}")).await;

    let answer = ok("GET", &format!("/{name}/_stats/docs,store"), None).await;
    let uuid =
        ok("GET", &format!("/{name}"), None).await[&name]["settings"]["index"]["uuid"].clone();
    assert_eq!(
        answer["_shards"],
        json!({"total": 2, "successful": 1, "failed": 0})
    );
    let index = &answer["indices"][&name];
    assert_eq!(index["uuid"], uuid);
    assert_eq!(keys(index), ["primaries", "total", "uuid"]);
    assert_eq!(keys(&index["primaries"]), ["docs", "store"]);
    assert_eq!(
        index["primaries"]["docs"],
        json!({"count": 3, "deleted": 0})
    );
    assert_eq!(
        keys(&index["primaries"]["store"]),
        ["reserved_in_bytes", "size_in_bytes"]
    );
    assert!(
        index["primaries"]["store"]["size_in_bytes"]
            .as_u64()
            .unwrap()
            > 0,
        "{index}"
    );
    assert_eq!(index["total"], index["primaries"]);

    let answer = ok("GET", &format!("/{name}/_stats"), None).await;
    let primaries = &answer["indices"][&name]["primaries"];
    assert_eq!(primaries["indexing"]["index_total"], 3, "{primaries}");
    assert_eq!(primaries["indexing"]["index_failed"], 0);
    assert!(
        primaries["search"]["query_total"].as_u64().unwrap() >= 1,
        "{primaries}"
    );
    assert!(
        primaries["refresh"]["total"].as_u64().unwrap() >= 1,
        "{primaries}"
    );
    for metric in ["docs", "store", "indexing", "search", "refresh"] {
        assert!(primaries[metric].is_object(), "{metric}: {primaries}");
    }

    let all = ok("GET", "/_stats/docs", None).await;
    assert!(
        all["_all"]["primaries"]["docs"]["count"].as_u64().unwrap() >= 3,
        "{all}"
    );
    assert_eq!(all["indices"][&name]["primaries"]["docs"]["count"], 3);

    assert_eq!(
        refused("GET", &format!("/{name}/_stats/bogus"), None).await,
        (
            400,
            "illegal_argument_exception".to_owned(),
            format!("request [/{name}/_stats/bogus] contains unrecognized metric: [bogus]")
        )
    );
    let (status, kind, _) = refused("GET", &format!("/{name}-missing/_stats"), None).await;
    assert_eq!((status, kind.as_str()), (404, "index_not_found_exception"));
    delete_index_quietly(&name).await;
}
