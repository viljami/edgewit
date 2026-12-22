//! `POST /{index}/_close` and `POST /{index}/_open`.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/close-index/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

async fn index_with_a_document(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"a": {"type": "long"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let (status, answer) = call(
        "PUT",
        &format!("/{name}/_doc/1?refresh=true"),
        Some(r#"{"a":1}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    name
}

fn closed() -> (u16, String, String) {
    (
        400,
        "index_closed_exception".to_owned(),
        "closed".to_owned(),
    )
}

#[tokio::test]
async fn a_closed_index_refuses_reads_and_writes_until_it_is_opened() {
    let name = index_with_a_document("close-reads").await;
    let prefix = name
        .rsplit_once('-')
        .map_or(name.as_str(), |(head, _)| head);

    let first = ok("POST", &format!("/{name}/_close"), None).await;
    let again = ok("POST", &format!("/{name}/_close"), None).await;
    let get = refused("GET", &format!("/{name}/_doc/1"), None).await;
    let write = refused("PUT", &format!("/{name}/_doc/2"), Some(r#"{"a":2}"#)).await;
    let search = refused("POST", &format!("/{name}/_search"), Some("{}")).await;
    let count = refused("GET", &format!("/{name}/_count"), None).await;
    let pattern = ok("POST", &format!("/{prefix}*/_search"), Some("{}")).await;
    let cat = ok("GET", &format!("/_cat/indices/{name}?format=json"), None).await;
    let settings = ok(
        "GET",
        &format!("/{name}/_settings/index.verified_before_close"),
        None,
    )
    .await;
    let bulk_body = format!("{{\"index\":{{\"_index\":\"{name}\",\"_id\":\"3\"}}}}\n{{\"a\":3}}\n");
    let bulk = ok("POST", "/_bulk", Some(&bulk_body)).await;
    let opened = ok("POST", &format!("/{name}/_open"), None).await;
    let after = ok("GET", &format!("/{name}/_count"), None).await;

    delete_index_quietly(&name).await;
    assert_eq!(
        first,
        json!({"acknowledged": true, "shards_acknowledged": true, "indices": {name.clone(): {"closed": true}}})
    );
    assert_eq!(
        again,
        json!({"acknowledged": true, "shards_acknowledged": false, "indices": {}})
    );
    for refusal in [get, write, search, count] {
        assert_eq!(refusal, closed());
    }
    assert_eq!(pattern["_shards"]["total"], 0, "{pattern}");
    assert_eq!(pattern["hits"]["total"]["value"], 0, "{pattern}");
    assert_eq!(cat[0]["status"], "close", "{cat}");
    assert_eq!(cat[0]["docs.count"], Value::Null, "{cat}");
    assert_eq!(
        settings[&name]["settings"]["index"]["verified_before_close"],
        "true"
    );
    assert_eq!(bulk["errors"], true, "{bulk}");
    assert_eq!(
        bulk["items"][0]["index"]["error"]["type"],
        "index_closed_exception"
    );
    assert_eq!(
        opened,
        json!({"acknowledged": true, "shards_acknowledged": true})
    );
    assert_eq!(after["count"], 1, "{after}");
}

#[tokio::test]
async fn closing_a_missing_index_or_with_an_unknown_parameter_is_refused() {
    let missing = unique_name("close-missing");

    let not_found = refused("POST", &format!("/{missing}/_close"), None).await;
    let unknown = refused("POST", &format!("/{missing}/_close?foo=1"), None).await;

    assert_eq!(
        not_found,
        (
            404,
            "index_not_found_exception".to_owned(),
            format!("no such index [{missing}]")
        )
    );
    assert_eq!(
        unknown,
        (
            400,
            "illegal_argument_exception".to_owned(),
            format!("request [/{missing}/_close] contains unrecognized parameter: [foo]")
        )
    );
}

/// An alias of a closed index refuses reads, whatever else it names; a wildcard that matches the alias leaves the
/// closed index out.
#[tokio::test]
async fn an_alias_of_a_closed_index_refuses_reads() {
    let closed_one = index_with_a_document("close-alias").await;
    let open_one = index_with_a_document("close-alias").await;
    let alias = format!("{closed_one}-alias");
    for index in [&closed_one, &open_one] {
        ok("PUT", &format!("/{index}/_alias/{alias}"), None).await;
    }
    ok("POST", &format!("/{closed_one}/_close"), None).await;

    let search = refused("GET", &format!("/{alias}/_search"), None).await;
    let count = refused("GET", &format!("/{alias}/_count"), None).await;
    let refresh = refused("POST", &format!("/{alias}/_refresh"), None).await;
    let stats = refused("GET", &format!("/{alias}/_stats"), None).await;
    let pattern = ok("GET", &format!("/{alias}*/_count"), None).await;

    for index in [&closed_one, &open_one] {
        delete_index_quietly(index).await;
    }
    for refusal in [search, count, refresh, stats] {
        assert_eq!(refusal, closed());
    }
    assert_eq!(pattern["count"], 1, "{pattern}");
}
