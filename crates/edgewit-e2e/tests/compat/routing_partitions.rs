//! Where `index.number_of_routing_shards` and `index.routing_partition_size` put documents: on the same shards as
//! OpenSearch, and a search with `routing` reads every shard its values may be on.
//! <https://docs.opensearch.org/3.10/field-types/metadata-fields/routing/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index with `settings` and 24 documents, `0` to `23`; when `partitioned`, routed to `t0` and `t1` by turns.
async fn filled(mut settings: Value, partitioned: bool) -> String {
    let name = unique_name("routing-partitions");
    settings["number_of_replicas"] = json!(0);
    let body = json!({"settings": settings, "mappings": {"_routing": {"required": partitioned}}});
    assert!(put_index(&name, Some(&body)).await.status().is_success());
    let bulk = (0..24)
        .map(|n| {
            let mut action = json!({"index": {"_index": name, "_id": n.to_string()}});
            if partitioned {
                action["index"]["routing"] = json!(format!("t{}", n % 2));
            }
            format!("{action}\n{}\n", json!({"n": n}))
        })
        .collect::<Vec<_>>()
        .concat();
    let written = ok("POST", "/_bulk?refresh=true", Some(&bulk)).await;
    assert_eq!(written["errors"], false, "{written}");
    name
}

/// The numbers of the documents `parameters` finds.
async fn found(name: &str, parameters: &str) -> Vec<u64> {
    let path = format!("/{name}/_search?size=99&sort=n&{parameters}");
    let answer = ok("GET", &path, None).await;
    let hits = answer["hits"]["hits"].as_array().expect("hits").iter();
    hits.filter_map(|hit| hit["_source"]["n"].as_u64())
        .collect()
}

#[rstest]
#[case::as_many_as_shards(
    json!({"number_of_shards": 4, "number_of_routing_shards": 4}),
    false,
    json!([[0, 17, 19, 20, 22], [6, 13], [3, 7, 8, 9, 12, 14, 16, 23], [1, 2, 4, 5, 10, 11, 15, 18, 21]]),
)]
#[case::three_times_the_shards(
    json!({"number_of_shards": 5, "number_of_routing_shards": 15}),
    false,
    json!([[0, 8, 12], [7, 13, 17, 18, 19, 22], [1, 5, 15, 21], [9, 10, 11, 14], [2, 3, 4, 6, 16, 20, 23]]),
)]
#[case::the_default(
    json!({"number_of_shards": 5}),
    false,
    json!([[3, 5, 9, 11, 13, 16, 17, 19], [4], [7, 8, 10, 14, 21], [0, 2, 6, 23], [1, 12, 15, 18, 20, 22]]),
)]
#[case::a_partition(
    json!({"number_of_shards": 4, "number_of_routing_shards": 8, "routing_partition_size": 3}),
    true,
    json!([[], [], [0, 2, 4, 5, 6, 7, 8, 11, 12, 13, 14, 16, 18, 20, 21], [1, 3, 9, 10, 15, 17, 19, 22, 23]]),
)]
#[tokio::test]
async fn documents_are_on_opensearchs_shards(
    #[case] settings: Value,
    #[case] partitioned: bool,
    #[case] shards: Value,
) {
    let name = filled(settings, partitioned).await;
    let mut on_shards = Vec::new();
    for shard in 0..shards.as_array().map_or(0, Vec::len) {
        on_shards.push(found(&name, &format!("preference=_shards:{shard}")).await);
    }
    let routing = if partitioned { "?routing=t1" } else { "" };
    let read = ok("GET", &format!("/{name}/_doc/9{routing}"), None).await;
    delete_index_quietly(&name).await;
    assert_eq!(json!(on_shards), shards);
    assert_eq!(read["found"], true, "{read}");
}

/// A partitioned index spreads one routing over several shards, and a search with it reads them all.
#[tokio::test]
async fn a_search_reads_the_whole_partition() {
    let settings =
        json!({"number_of_shards": 4, "number_of_routing_shards": 8, "routing_partition_size": 3});
    let name = filled(settings, true).await;
    let count = ok("GET", &format!("/{name}/_count?routing=t0"), None).await;
    let shown = ok("GET", &format!("/{name}/_settings"), None).await;
    let path = format!("/{name}/_delete_by_query?routing=t0&refresh=true");
    let query = r#"{"query":{"range":{"n":{"lt":100}}}}"#;
    let deleted = ok("POST", &path, Some(query)).await;
    delete_index_quietly(&name).await;
    assert_eq!(count["_shards"]["total"], 2, "{count}");
    assert_eq!(count["count"], 24, "{count}");
    assert_eq!(deleted["deleted"], 24, "{deleted}");
    let index = &shown[&name]["settings"]["index"];
    assert_eq!(index["routing_partition_size"], "3", "{shown}");
    assert_eq!(index["number_of_routing_shards"], "8", "{shown}");
}

const REQUIRED: &str = r#"{"_routing":{"required":true}}"#;

#[rstest]
#[case::not_required(
    json!({"number_of_shards": 4, "routing_partition_size": 2}),
    "{}",
    "mapping type [_doc] must have routing required for partitioned index [NAME]"
)]
#[case::zero(
    json!({"number_of_shards": 4, "routing_partition_size": 0}),
    REQUIRED,
    "Failed to parse value [0] for setting [index.routing_partition_size] must be >= 1"
)]
#[case::not_a_number(
    json!({"number_of_shards": 4, "routing_partition_size": "x"}),
    REQUIRED,
    "Failed to parse value [x] for setting [index.routing_partition_size]"
)]
#[case::as_large_as_the_index(
    json!({"number_of_shards": 4, "number_of_routing_shards": 8, "routing_partition_size": 8}),
    REQUIRED,
    "routing partition size [8] should be a positive number less than the number of shards [8] for [NAME]"
)]
#[tokio::test]
async fn bad_partition_sizes_are_refused(
    #[case] settings: Value,
    #[case] mappings: &str,
    #[case] reason: &str,
) {
    let name = unique_name("routing-partitions-bad");
    let mappings: Value = serde_json::from_str(mappings).expect("JSON");
    let body = json!({"settings": settings, "mappings": mappings}).to_string();
    let answer = refused("PUT", &format!("/{name}"), Some(&body)).await;
    delete_index_quietly(&name).await;
    assert_eq!(
        answer,
        (
            400,
            "illegal_argument_exception".to_owned(),
            reason.replace("NAME", &name)
        )
    );
}

#[rstest]
#[case::one_needs_no_routing(json!({"number_of_shards": 1, "routing_partition_size": 1}), "{}")]
#[case::more_than_the_shards(json!({"number_of_shards": 1, "routing_partition_size": 2}), REQUIRED)]
#[tokio::test]
async fn these_partition_sizes_are_accepted(#[case] settings: Value, #[case] mappings: &str) {
    let name = unique_name("routing-partitions-good");
    let mappings: Value = serde_json::from_str(mappings).expect("JSON");
    let body = json!({"settings": settings, "mappings": mappings}).to_string();
    let answer = ok("PUT", &format!("/{name}"), Some(&body)).await;
    delete_index_quietly(&name).await;
    assert_eq!(answer["acknowledged"], true);
}

#[tokio::test]
async fn a_partition_size_cannot_change() {
    let name = filled(
        json!({"number_of_shards": 4, "routing_partition_size": 2}),
        true,
    )
    .await;
    let shown = ok("GET", &format!("/{name}/_settings"), None).await;
    let body = r#"{"index.routing_partition_size":3}"#;
    let answer = refused("PUT", &format!("/{name}/_settings"), Some(body)).await;
    delete_index_quietly(&name).await;
    let uuid = shown[&name]["settings"]["index"]["uuid"]
        .as_str()
        .expect("a uuid");
    let reason = format!(
        "Can't update non dynamic settings [[index.routing_partition_size]] for open indices [[{name}/{uuid}]]"
    );
    assert_eq!(
        answer,
        (400, "illegal_argument_exception".to_owned(), reason)
    );
}
