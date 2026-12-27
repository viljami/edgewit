//! Where the shards of an index are and what is in them: `_search_shards`, `_segments` and `_shard_stores`.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search-shards/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/segment/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/shard-stores/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index of two shards whose only copies are its primaries, with a document in each, routed `x` and `y`.
async fn two_shards() -> String {
    let name = unique_name("shard-apis");
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"properties": {"k": {"type": "keyword"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let lines = ["x", "y"].map(|id| {
        format!("{{\"index\":{{\"_id\":\"{id}\",\"routing\":\"{id}\"}}}}\n{{\"k\":\"a\"}}\n")
    });
    let path = format!("/{name}/_bulk");
    assert_eq!(
        ok("POST", &path, Some(&lines.concat())).await["errors"],
        false
    );
    for api in ["_refresh", "_flush"] {
        ok("POST", &format!("/{name}/{api}"), None).await;
    }
    name
}

/// The number of each shard in the answer, by its place, with the copies of each.
fn numbers(answer: &Value) -> Vec<Vec<u64>> {
    let copies = |group: &Value| {
        let copies = group.as_array().unwrap().iter();
        copies.map(|copy| copy["shard"].as_u64().unwrap()).collect()
    };
    let groups = answer["shards"].as_array().unwrap();
    groups.iter().map(copies).collect()
}

#[tokio::test]
async fn search_shards_shows_the_copies_a_search_reads() {
    let name = two_shards().await;
    let answer = ok("GET", &format!("/{name}/_search_shards"), None).await;
    delete_index_quietly(&name).await;

    assert_eq!(numbers(&answer), [[0], [1]]);
    assert_eq!(answer["indices"], json!({ name.as_str(): {} }));
    let mut copy = answer["shards"][1][0].clone();
    let node = copy["node"].take();
    assert!(copy["allocation_id"]["id"].take().is_string());
    assert_eq!(
        copy,
        json!({
            "state": "STARTED", "primary": true, "searchOnly": false, "node": null, "relocating_node": null,
            "shard": 1, "index": name, "allocation_id": {"id": null},
        })
    );
    let nodes = answer["nodes"].as_object().unwrap();
    assert_eq!(nodes.keys().collect::<Vec<_>>(), [node.as_str().unwrap()]);
    for part in ["name", "ephemeral_id", "transport_address"] {
        assert!(nodes[node.as_str().unwrap()][part].is_string(), "{part}");
    }
}

/// `x` is in shard 1 and `y` in shard 0.
#[rstest]
#[case::a_routing("routing=x", json!([[1]]))]
#[case::routings("routing=y,x", json!([[0], [1]]))]
#[case::a_shard("preference=_shards:0", json!([[0]]))]
#[case::no_shard("preference=_shards:7", json!([]))]
#[case::a_shard_the_routing_leaves_out("preference=_shards:0&routing=x", json!([]))]
#[case::primaries("preference=_primary", json!([[0], [1]]))]
#[case::replicas("preference=_replica", json!([[], []]))]
#[case::local("local=true&preference=_local", json!([[0], [1]]))]
#[tokio::test]
async fn search_shards_takes_what_leads_a_search(#[case] parameters: &str, #[case] shards: Value) {
    let name = two_shards().await;
    let path = format!("/{name}/_search_shards?{parameters}");
    let answer = ok("POST", &path, None).await;
    delete_index_quietly(&name).await;
    assert_eq!(json!(numbers(&answer)), shards);
}

#[tokio::test]
async fn search_shards_of_an_alias_names_it() {
    let name = two_shards().await;
    let actions = json!({"actions": [
        {"add": {"index": name, "alias": format!("{name}-all")}},
        {"add": {"index": name, "alias": format!("{name}-x"), "routing": "x"}},
        {"add": {"index": name, "alias": format!("{name}-b")}},
    ]});
    ok("POST", "/_aliases", Some(&actions.to_string())).await;
    let shards = |expression: String| async move {
        ok("GET", &format!("/{expression}/_search_shards"), None).await
    };
    let routed = shards(format!("{name}-x")).await;
    let two = shards(format!("{name}-b,{name}-all")).await;
    let both = shards(format!("{name},{name}-x")).await;
    delete_index_quietly(&name).await;

    assert_eq!(numbers(&routed), [[1]]);
    let named = json!({ name.as_str(): {"aliases": [format!("{name}-x")]} });
    assert_eq!(routed["indices"], named);
    let named = json!({ name.as_str(): {"aliases": [format!("{name}-all"), format!("{name}-b")]} });
    assert_eq!(two["indices"], named);
    assert_eq!(numbers(&both), [[0], [1]]);
}

#[tokio::test]
async fn search_shards_leaves_missing_indices_out() {
    let nothing = json!({"nodes": {}, "indices": {}, "shards": []});
    let missing = unique_name("shard-apis-none");
    for path in [missing.clone(), format!("{missing}*")] {
        assert_eq!(
            ok("GET", &format!("/{path}/_search_shards"), None).await,
            nothing
        );
    }
    let path = format!("/{missing}*/_search_shards?allow_no_indices=false");
    let error = refused("GET", &path, None).await;
    assert_eq!(error.0, 404, "{error:?}");
}

#[tokio::test]
async fn segments_shows_the_segments_of_each_shard() {
    let name = two_shards().await;
    let answer = ok("GET", &format!("/{name}/_segments?verbose=true"), None).await;
    delete_index_quietly(&name).await;

    assert_eq!(
        answer["_shards"],
        json!({"total": 2, "successful": 2, "failed": 0})
    );
    let shards = &answer["indices"][&name]["shards"];
    assert_eq!(shards.as_object().unwrap().len(), 2);
    let copy = &shards["1"][0];
    assert_eq!(copy["routing"]["state"], "STARTED");
    assert_eq!(copy["routing"]["primary"], true);
    assert!(copy["routing"]["node"].is_string());
    assert_eq!(copy["num_committed_segments"], 1);
    assert_eq!(copy["num_search_segments"], 1);
    let segment = &copy["segments"]["_0"];
    assert_eq!(segment["generation"], 0);
    assert_eq!(segment["num_docs"], 1);
    assert_eq!(segment["deleted_docs"], 0);
    assert!(segment["size_in_bytes"].as_u64().unwrap() > 0);
    assert_eq!(segment["memory_in_bytes"], 0);
    assert_eq!(segment["committed"], true);
    assert_eq!(segment["search"], true);
    assert!(segment["version"].is_string());
    assert!(segment["compound"].is_boolean());
}

#[tokio::test]
async fn an_index_without_documents_has_no_segments() {
    let name = unique_name("shard-apis-empty");
    let body = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 1}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mut answer = ok("GET", &format!("/{name}/_segments"), None).await;
    delete_index_quietly(&name).await;

    let copy = &mut answer["indices"][&name]["shards"]["0"][0];
    copy["routing"]["node"].take();
    assert_eq!(
        *copy,
        json!({
            "routing": {"state": "STARTED", "primary": true, "node": null},
            "num_committed_segments": 0, "num_search_segments": 0, "segments": {},
        })
    );
    assert_eq!(
        answer["_shards"],
        json!({"total": 2, "successful": 1, "failed": 0})
    );
}

#[rstest]
#[case::green("status=green", 2)]
#[case::all("status=all", 2)]
#[case::some("status=yellow,green", 2)]
#[case::red("status=red", 0)]
#[case::those_that_need_care("", 0)]
#[tokio::test]
async fn shard_stores_shows_the_copies_of_shards_in_a_state(
    #[case] parameters: &str,
    #[case] count: usize,
) {
    let name = two_shards().await;
    let answer = ok("GET", &format!("/{name}/_shard_stores?{parameters}"), None).await;
    delete_index_quietly(&name).await;
    let shards = answer["indices"][&name]["shards"].as_object();
    assert_eq!(shards.map_or(0, serde_json::Map::len), count, "{answer}");
    assert_eq!(answer["indices"].as_object().unwrap().len(), count / 2);
    for shard in shards.into_iter().flat_map(serde_json::Map::values) {
        let stores = shard["stores"].as_array().unwrap();
        assert_eq!(stores.len(), 1);
        assert_eq!(stores[0]["allocation"], "primary");
        assert!(stores[0]["allocation_id"].is_string());
        let nodes = stores[0].as_object().unwrap().values();
        assert_eq!(nodes.filter(|node| node["name"].is_string()).count(), 1);
    }
}

/// A shard without all its replicas is yellow, which `_shard_stores` shows by default.
#[tokio::test]
async fn shard_stores_shows_shards_that_lack_a_copy() {
    let name = unique_name("shard-apis-yellow");
    let body = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 1}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let answer = ok("GET", &format!("/{name}/_shard_stores"), None).await;
    delete_index_quietly(&name).await;
    let stores = &answer["indices"][&name]["shards"]["0"]["stores"];
    assert_eq!(stores.as_array().unwrap().len(), 1, "{answer}");
}

#[rstest]
#[case::search_shards("/_search_shards?slice=1", "illegal_argument_exception")]
#[case::unknown_preference("/_search_shards?preference=_bogus", "illegal_argument_exception")]
#[case::segments("/_segments?bogus=1", "illegal_argument_exception")]
#[case::segments_of_nothing("/{none}/_segments", "index_not_found_exception")]
#[case::stores("/_shard_stores?bogus=1", "illegal_argument_exception")]
#[case::stores_of_nothing("/{none}/_shard_stores", "index_not_found_exception")]
#[case::an_unknown_state("/_shard_stores?status=blue", "illegal_argument_exception")]
#[tokio::test]
async fn requests_no_shard_answers_are_refused(#[case] path: &str, #[case] kind: &str) {
    let name = two_shards().await;
    let path = path.replace("{none}", &unique_name("shard-apis-none"));
    let error = refused("GET", &path, None).await;
    delete_index_quietly(&name).await;
    assert_eq!(error.1, kind, "{error:?}");
}

#[rstest]
#[case::segments("_segments", json!({"_shards": {"total": 0, "successful": 0, "failed": 0}, "indices": {}}))]
#[case::stores("_shard_stores", json!({"indices": {}}))]
#[tokio::test]
async fn a_wildcard_may_reach_no_index(#[case] api: &str, #[case] nothing: Value) {
    let missing = unique_name("shard-apis-none");
    for expression in [
        format!("{missing}*/{api}"),
        format!("{missing}/{api}?ignore_unavailable=true"),
    ] {
        let (status, answer) = call("GET", &format!("/{expression}"), None).await;
        assert_eq!((status, &answer), (StatusCode::OK, &nothing));
    }
}

/// A `slice` divides the shards that a search of an index reads, those of its `routing` and `preference`.
#[rstest]
#[case::first("", json!({"id": 0, "max": 2}), json!([[0], [2]]))]
#[case::second("", json!({"id": 1, "max": 2}), json!([[1], [3]]))]
#[case::uneven("", json!({"id": 0, "max": 3}), json!([[0], [3]]))]
#[case::more_than_shards("", json!({"id": 5, "max": 8}), json!([[1]]))]
#[case::by_a_field("", json!({"field": "k", "id": 0, "max": 4}), json!([[0]]))]
#[case::texts("", json!({"id": "0", "max": "2"}), json!([[0], [2]]))]
#[case::no_max("", json!({"id": 0}), json!([[0], [1], [2], [3]]))]
#[case::no_id("", json!({"max": 2}), json!([]))]
#[case::some_shards("?preference=_shards:1,2", json!({"id": 0, "max": 2}), json!([[1]]))]
#[case::id_too_large("", json!({"id": 3, "max": 2}), json!(["[1:24] [slice] failed to parse field [max]", "max must be greater than id"]))]
#[case::unknown("", json!({"id": 0, "max": 2, "x": 1}), json!(["[1:26] [slice] unknown field [x]", null]))]
#[case::number("", json!(1), json!(["Unknown key for a VALUE_NUMBER in [slice].", null]))]
#[tokio::test]
async fn a_slice_reads_a_part_of_the_shards(
    #[case] parameters: &str,
    #[case] slice: Value,
    #[case] expected: Value,
) {
    let name = unique_name("sliced-shards");
    let body = json!({"settings": {"number_of_shards": 4, "number_of_replicas": 0}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), 200);
    let path = format!("/{name}/_search_shards{parameters}");
    let asked = json!({"slice": slice}).to_string();
    let (status, answer) = call("GET", &path, Some(&asked)).await;
    delete_index_quietly(&name).await;
    if status == 200 {
        assert_eq!(json!(numbers(&answer)), expected);
    } else {
        let error = &answer["error"];
        assert_eq!(
            json!([error["reason"], error["caused_by"]["reason"]]),
            expected
        );
    }
}
