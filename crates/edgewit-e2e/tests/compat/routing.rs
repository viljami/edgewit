//! Custom `routing`: a document written with one lives on the routing's shard, is read, updated and deleted with it,
//! and shows it as `_routing`; a search with `routing` reads only those shards; `_routing.required` refuses a write
//! or read without one. <https://docs.opensearch.org/3.10/field-types/metadata-fields/routing/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// A fresh index of `shards` shards with `mappings`.
async fn routed_index(prefix: &str, shards: u32, mappings: Value) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": shards, "number_of_replicas": 0},
        "mappings": mappings,
    });
    assert!(put_index(&name, Some(&body)).await.status().is_success());
    name
}

/// The ids and `_routing`s of a search's hits, sorted by id.
fn hits(answer: &Value) -> Vec<(String, Value)> {
    let mut hits: Vec<(String, Value)> = answer["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| {
            let id = hit["_id"].as_str().expect("an id").to_owned();
            (id, hit["_routing"].clone())
        })
        .collect();
    hits.sort_by(|left, right| left.0.cmp(&right.0));
    hits
}

#[tokio::test]
async fn a_routed_document_is_read_updated_and_deleted_with_its_routing() {
    let name = routed_index("routing-doc", 3, json!({})).await;
    let (created, _) = call(
        "PUT",
        &format!("/{name}/_doc/1?routing=a&refresh=true"),
        Some(r#"{"x":1}"#),
    )
    .await;
    let (status, unrouted) = call("GET", &format!("/{name}/_doc/1"), None).await;
    let routed = ok("GET", &format!("/{name}/_doc/1?routing=a"), None).await;
    let updated = ok(
        "POST",
        &format!("/{name}/_update/1?routing=a&refresh=true&_source=true"),
        Some(r#"{"doc":{"y":2}}"#),
    )
    .await;
    let mget = ok(
        "POST",
        "/_mget",
        Some(&json!({"docs": [{"_index": name, "_id": "1", "routing": "a"}, {"_index": name, "_id": "1"}]}).to_string()),
    )
    .await;
    let by_url = ok(
        "POST",
        &format!("/{name}/_mget?routing=a"),
        Some(r#"{"ids":["1"]}"#),
    )
    .await;
    let deleted = ok("DELETE", &format!("/{name}/_doc/1?routing=a"), None).await;
    delete_index_quietly(&name).await;
    assert_eq!(created.as_u16(), 201);
    assert_eq!(status.as_u16(), 404);
    assert_eq!(
        unrouted,
        json!({"_index": name, "_id": "1", "found": false})
    );
    assert_eq!(
        routed,
        json!({
            "_index": name, "_id": "1", "_version": 1, "_seq_no": 0, "_primary_term": 1,
            "_routing": "a", "found": true, "_source": {"x": 1},
        })
    );
    assert_eq!(updated["result"], "updated");
    assert_eq!(updated["get"]["_source"], json!({"x": 1, "y": 2}));
    assert_eq!(mget["docs"][0]["_routing"], "a");
    assert_eq!(mget["docs"][0]["_source"], json!({"x": 1, "y": 2}));
    assert_eq!(
        mget["docs"][1],
        json!({"_index": name, "_id": "1", "found": false})
    );
    assert_eq!(by_url["docs"][0]["_routing"], "a");
    assert_eq!(deleted["result"], "deleted");
}

#[tokio::test]
async fn bulk_routes_each_action_by_its_own_routing_or_the_requests() {
    let name = routed_index("routing-bulk", 3, json!({})).await;
    let bulk = [
        json!({"index": {"_index": name, "_id": "1", "routing": "a"}}),
        json!({"x": 1}),
        json!({"index": {"_index": name, "_id": "2"}}),
        json!({"x": 2}),
        json!({"update": {"_index": name, "_id": "1", "routing": "a"}}),
        json!({"doc": {"y": 1}}),
    ]
    .map(|line| format!("{line}\n"))
    .concat();
    let written = ok("POST", "/_bulk?routing=q&refresh=true", Some(&bulk)).await;
    let first = ok("GET", &format!("/{name}/_doc/1?routing=a"), None).await;
    let second = ok("GET", &format!("/{name}/_doc/2?routing=q"), None).await;
    let unknown = refused(
        "POST",
        "/_bulk",
        Some(&format!(
            "{}\n{}\n",
            json!({"index": {"_index": name, "_id": "3", "_routing": "z"}}),
            json!({})
        )),
    )
    .await;
    delete_index_quietly(&name).await;
    assert_eq!(written["errors"], false);
    assert_eq!(first["_routing"], "a");
    assert_eq!(first["_source"], json!({"x": 1, "y": 1}));
    assert_eq!(second["_routing"], "q");
    assert_eq!(
        unknown,
        (
            400,
            "illegal_argument_exception".to_owned(),
            "Action/metadata line [1] contains an unknown parameter [_routing]".to_owned()
        )
    );
}

#[tokio::test]
async fn a_search_with_routing_reads_only_the_routings_shards() {
    let name = routed_index("routing-search", 3, json!({})).await;
    let bulk = [("1", "a"), ("5", "q"), ("6", "")]
        .map(|(id, routing)| {
            let mut action = json!({"index": {"_index": name, "_id": id}});
            if !routing.is_empty() {
                action["index"]["routing"] = json!(routing);
            }
            format!("{action}\n{}\n", json!({"x": 1}))
        })
        .concat();
    ok("POST", "/_bulk?refresh=true", Some(&bulk)).await;
    let a = ok("GET", &format!("/{name}/_search?routing=a"), None).await;
    let b = ok("GET", &format!("/{name}/_search?routing=b"), None).await;
    let all = ok("GET", &format!("/{name}/_search"), None).await;
    let count = ok("GET", &format!("/{name}/_count?routing=a,b"), None).await;
    let msearch = format!(
        "{}\n{{}}\n{}\n{{}}\n",
        json!({"index": name, "routing": "a"}),
        json!({"index": name})
    );
    let multi = ok("POST", "/_msearch", Some(&msearch)).await;
    delete_index_quietly(&name).await;
    let routed = |id: &str, routing: &str| (id.to_owned(), json!(routing));
    assert_eq!(a["_shards"]["total"], 1);
    assert_eq!(hits(&a), [routed("1", "a"), routed("5", "q")]);
    assert_eq!(b["_shards"]["total"], 1);
    assert_eq!(hits(&b), [("6".to_owned(), Value::Null)]);
    assert_eq!(hits(&all).len(), 3);
    assert_eq!(count["count"], 3);
    assert_eq!(count["_shards"]["total"], 2);
    assert_eq!(multi["responses"][0]["_shards"]["total"], 1);
    assert_eq!(hits(&multi["responses"][0]), hits(&a));
    assert_eq!(hits(&multi["responses"][1]).len(), 3);
}

/// A scroll and a point in time read the shards their `routing` and `preference` ask for, as a search does.
#[rstest]
#[case::routing("routing=a", &["1", "5"])]
#[case::another_routing("routing=b", &["6"])]
#[case::several_routings("routing=a,b", &["1", "5", "6"])]
#[case::a_shard("preference=_shards:0", &["1", "5"])]
#[case::a_routing_and_its_shard("routing=a&preference=_shards:0", &["1", "5"])]
#[tokio::test]
async fn a_scroll_and_a_point_in_time_read_the_shards_they_are_asked_to(
    #[case] parameters: &str,
    #[case] expected: &[&str],
) {
    let name = routed_index("routing-held", 3, json!({})).await;
    let bulk = [("1", "a"), ("5", "q"), ("6", "b")]
        .map(|(id, routing)| {
            let action = json!({"index": {"_index": name, "_id": id, "routing": routing}});
            format!("{action}\n{}\n", json!({"x": 1}))
        })
        .concat();
    ok("POST", "/_bulk?refresh=true", Some(&bulk)).await;
    let search = ok("GET", &format!("/{name}/_search?{parameters}"), None).await;
    let path = format!("/{name}/_search?scroll=1m&{parameters}");
    let scroll = ok("POST", &path, None).await;
    let path = format!("/{name}/_search/point_in_time?keep_alive=1m&{parameters}");
    let pit = ok("POST", &path, None).await;
    let id = &pit["pit_id"];
    let body = json!({"pit": {"id": id}}).to_string();
    let in_pit = ok("POST", "/_search", Some(&body)).await;
    let done = json!({"scroll_id": scroll["_scroll_id"]}).to_string();
    ok("DELETE", "/_search/scroll", Some(&done)).await;
    let done = json!({"pit_id": id}).to_string();
    ok("DELETE", "/_search/point_in_time", Some(&done)).await;
    delete_index_quietly(&name).await;

    let shards = &search["_shards"]["total"];
    for (what, found) in [("search", &search), ("scroll", &scroll), ("pit", &in_pit)] {
        let ids: Vec<String> = hits(found).into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, expected, "{what}: {found}");
        assert_eq!(&found["_shards"]["total"], shards, "{what}: {found}");
    }
    assert_eq!(&pit["_shards"]["total"], shards, "{pit}");
}

#[tokio::test]
async fn a_required_routing_refuses_writes_and_reads_without_one() {
    let name = routed_index(
        "routing-required",
        1,
        json!({"_routing": {"required": true}}),
    )
    .await;
    let missing = format!("routing is required for [{name}]/[1]");
    let index = refused("PUT", &format!("/{name}/_doc/1"), Some("{}")).await;
    let get = refused("GET", &format!("/{name}/_doc/1"), None).await;
    let delete = refused("DELETE", &format!("/{name}/_doc/1"), None).await;
    let update = refused("POST", &format!("/{name}/_update/1"), Some(r#"{"doc":{}}"#)).await;
    let bulk = [
        json!({"index": {"_index": name, "_id": "1"}}),
        json!({"x": 1}),
        json!({"index": {"_index": name, "_id": "2", "routing": "z"}}),
        json!({"x": 1}),
    ]
    .map(|line| format!("{line}\n"))
    .concat();
    let items = ok("POST", "/_bulk", Some(&bulk)).await;
    let mget = ok(
        "POST",
        "/_mget",
        Some(&json!({"docs": [{"_index": name, "_id": "1"}]}).to_string()),
    )
    .await;
    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
    delete_index_quietly(&name).await;
    let refusal = (400, "routing_missing_exception".to_owned(), missing.clone());
    for answer in [index, get, delete, update] {
        assert_eq!(answer, refusal);
    }
    assert_eq!(items["items"][0]["index"]["status"], 400);
    assert_eq!(
        items["items"][0]["index"]["error"],
        json!({
            "type": "routing_missing_exception",
            "reason": format!("routing is required for [{name}]/[1]"),
            "index": name, "index_uuid": "_na_",
        })
    );
    assert_eq!(items["items"][1]["index"]["status"], 201);
    assert_eq!(
        mget["docs"][0]["error"]["type"],
        "routing_missing_exception"
    );
    assert_eq!(
        mapping[&name]["mappings"]["_routing"],
        json!({"required": true})
    );
}

#[rstest]
#[case::not_a_boolean(
    json!({"_routing": {"required": "yes"}}),
    "mapper_parsing_exception",
    "Failed to parse mapping [_doc]: Failed to parse value [yes] as only [true] or [false] are allowed."
)]
#[case::unknown_parameter(
    json!({"_routing": {"x": 1}}),
    "mapper_parsing_exception",
    "Failed to parse mapping [_doc]: unknown parameter [x] on mapper [_routing] of type [null]"
)]
#[case::not_an_object(
    json!({"_routing": true}),
    "mapper_parsing_exception",
    "Failed to parse mapping [_doc]: [_parent] must be an object containing [type]"
)]
#[tokio::test]
async fn bad_routing_mappings_are_refused(
    #[case] mappings: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let name = unique_name("routing-bad");
    let body = json!({"mappings": mappings}).to_string();
    let answer = refused("PUT", &format!("/{name}"), Some(&body)).await;
    delete_index_quietly(&name).await;
    assert_eq!(answer, (400, kind.to_owned(), reason.to_owned()));
}

#[rstest]
#[case::to_required(false, true)]
#[case::to_optional(true, false)]
#[tokio::test]
async fn required_routing_cannot_change(#[case] from: bool, #[case] to: bool) {
    let name = routed_index("routing-change", 1, json!({"_routing": {"required": from}})).await;
    let body = json!({"_routing": {"required": to}}).to_string();
    let answer = refused("PUT", &format!("/{name}/_mapping"), Some(&body)).await;
    let same = json!({"_routing": {"required": from}}).to_string();
    let unchanged = ok("PUT", &format!("/{name}/_mapping"), Some(&same)).await;
    delete_index_quietly(&name).await;
    assert_eq!(
        answer,
        (
            400,
            "illegal_argument_exception".to_owned(),
            format!(
                "Mapper for [_routing] conflicts with existing mapper:\n\tCannot update parameter [required] from \
                 [{from}] to [{to}]"
            )
        )
    );
    assert_eq!(unchanged, json!({"acknowledged": true}));
}
