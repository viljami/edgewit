//! `routing` where a request writes many documents: `_delete_by_query` and `_update_by_query` read only the shards
//! they are asked to and keep each document's routing, `_reindex` writes with its `dest.routing`, and an ingest
//! pipeline may set or remove `_routing`. <https://docs.opensearch.org/3.10/field-types/metadata-fields/routing/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// A fresh index of three shards with `mappings`.
async fn index(prefix: &str, mappings: Value) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": 3, "number_of_replicas": 0},
        "mappings": mappings,
    });
    assert!(put_index(&name, Some(&body)).await.status().is_success());
    name
}

/// An index with documents 0 to 8, routed by turns to `a` (shard 0), `b` (shard 2) and `e` (shard 1), and document
/// `plain` without a routing (shard 2).
async fn routed(prefix: &str) -> String {
    let name = index(prefix, json!({})).await;
    let bulk = (0..10)
        .map(|n| {
            let mut action = json!({"index": {"_index": name, "_id": n.to_string()}});
            match n {
                9 => action["index"]["_id"] = json!("plain"),
                _ => action["index"]["routing"] = json!(["a", "b", "e"][n % 3]),
            }
            format!("{action}\n{}\n", json!({"n": n}))
        })
        .collect::<Vec<_>>()
        .concat();
    ok("POST", "/_bulk?refresh=true", Some(&bulk)).await;
    name
}

/// Every document of `name` as `id:routing`, sorted; the id alone when it has no routing.
async fn documents(name: &str) -> Vec<String> {
    let answer = ok("GET", &format!("/{name}/_search?size=100"), None).await;
    let mut found: Vec<String> = answer["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| {
            let id = hit["_id"].as_str().expect("an id");
            hit["_routing"]
                .as_str()
                .map_or_else(|| id.to_owned(), |routing| format!("{id}:{routing}"))
        })
        .collect();
    found.sort();
    found
}

const ALL: [&str; 10] = [
    "0:a", "1:b", "2:e", "3:a", "4:b", "5:e", "6:a", "7:b", "8:e", "plain",
];

#[rstest]
#[case::one("routing=a", &["0:a", "3:a", "6:a"])]
#[case::two("routing=a,e", &["0:a", "2:e", "3:a", "5:e", "6:a", "8:e"])]
#[case::empty("routing=", &[])]
#[case::a_shard("preference=_shards:0", &["0:a", "3:a", "6:a"])]
#[case::a_routing_off_the_shard("routing=b&preference=_shards:0", &[])]
#[case::none("", &ALL)]
#[tokio::test]
async fn a_delete_by_query_reads_the_shards_it_is_asked_to(
    #[case] parameters: &str,
    #[case] gone: &[&str],
) {
    let name = routed("routing-delete-by").await;
    let answer = ok(
        "POST",
        &format!("/{name}/_delete_by_query?refresh=true&{parameters}"),
        Some(r#"{"query":{"match_all":{}}}"#),
    )
    .await;
    let left = documents(&name).await;
    delete_index_quietly(&name).await;
    assert_eq!(answer["deleted"], gone.len(), "{answer}");
    assert_eq!(answer["total"], gone.len(), "{answer}");
    let expected: Vec<&str> = ALL.into_iter().filter(|doc| !gone.contains(doc)).collect();
    assert_eq!(left, expected);
}

#[rstest]
#[case::one("routing=a", 3)]
#[case::none("", 10)]
#[tokio::test]
async fn an_update_by_query_keeps_each_routing(#[case] parameters: &str, #[case] updated: usize) {
    let name = routed("routing-update-by").await;
    let answer = ok(
        "POST",
        &format!("/{name}/_update_by_query?refresh=true&{parameters}"),
        None,
    )
    .await;
    let left = documents(&name).await;
    let one = ok("GET", &format!("/{name}/_doc/3?routing=a"), None).await;
    delete_index_quietly(&name).await;
    assert_eq!(answer["updated"], updated, "{answer}");
    assert_eq!(left, ALL);
    assert_eq!(
        (&one["_version"], &one["_routing"]),
        (&json!(2), &json!("a"))
    );
}

#[tokio::test]
async fn a_by_query_refuses_an_unknown_preference() {
    let name = index("routing-by-bad", json!({})).await;
    let path = format!("/{name}/_delete_by_query?preference=_bogus");
    let answer = refused("POST", &path, Some(r#"{"query":{"match_all":{}}}"#)).await;
    delete_index_quietly(&name).await;
    assert_eq!(
        answer,
        (
            400,
            "illegal_argument_exception".to_owned(),
            "no Preference for [_bogus]".to_owned()
        )
    );
}

/// An empty `routing` names no value, so a search with it reads no shard.
#[tokio::test]
async fn a_search_with_an_empty_routing_reads_no_shard() {
    let name = routed("routing-empty").await;
    let count = ok("GET", &format!("/{name}/_count?routing="), None).await;
    let search = ok("GET", &format!("/{name}/_search?routing=,"), None).await;
    delete_index_quietly(&name).await;
    assert_eq!(count["count"], 0, "{count}");
    assert_eq!(count["_shards"]["total"], 0, "{count}");
    assert_eq!(search["hits"]["hits"], json!([]), "{search}");
    assert_eq!(search["_shards"]["total"], 0, "{search}");
}

#[rstest]
#[case::keep("keep", ["0:a", "1:b", "plain"])]
#[case::empty("", ["0:a", "1:b", "plain"])]
#[case::discard("discard", ["0", "1", "plain"])]
#[case::a_value("=x,y", ["0:x,y", "1:x,y", "plain:x,y"])]
#[case::an_empty_value("=", ["0", "1", "plain"])]
#[tokio::test]
async fn a_reindex_writes_with_its_dest_routing(
    #[case] routing: &str,
    #[case] expected: [&str; 3],
) {
    let source = routed("routing-from").await;
    let dest = index("routing-to", json!({})).await;
    let body = json!({
        "source": {"index": source, "query": {"terms": {"n": [0, 1, 9]}}},
        "dest": {"index": dest, "routing": routing},
    });
    let answer = ok("POST", "/_reindex?refresh=true", Some(&body.to_string())).await;
    let copied = documents(&dest).await;
    delete_index_quietly(&source).await;
    delete_index_quietly(&dest).await;
    assert_eq!(answer["created"], 3, "{answer}");
    assert_eq!(copied, expected);
}

#[tokio::test]
async fn a_reindex_refuses_an_unknown_dest_routing() {
    let body = json!({"source": {"index": "a"}, "dest": {"index": "b", "routing": "bogus"}});
    let answer = refused("POST", "/_reindex", Some(&body.to_string())).await;
    assert_eq!(
        answer,
        (
            400,
            "action_request_validation_exception".to_owned(),
            "Validation Failed: 1: routing must be unset, [keep], [discard] or [=<some new value>];"
                .to_owned()
        )
    );
}

#[rstest]
#[case::null(Value::Null, "VALUE_NULL")]
#[case::number(json!(5), "VALUE_NUMBER")]
#[case::list(json!(["a"]), "START_ARRAY")]
#[tokio::test]
async fn a_dest_routing_is_a_string(#[case] routing: Value, #[case] token: &str) {
    let body = json!({"source": {"index": "a"}, "dest": {"index": "b", "routing": routing}});
    let (status, answer) = call("POST", "/_reindex", Some(&body.to_string())).await;
    assert_eq!(status.as_u16(), 400, "{answer}");
    let error = &answer["error"];
    assert_eq!(error["type"], "x_content_parse_exception");
    let ends = |value: &Value, end: &str| value.as_str().is_some_and(|text| text.ends_with(end));
    assert!(
        ends(&error["reason"], "[reindex] failed to parse field [dest]"),
        "{answer}"
    );
    let cause = format!("[dest] routing doesn't support values of type: {token}");
    assert!(ends(&error["caused_by"]["reason"], &cause), "{answer}");
}

/// A copy without the routing its destination requires fails, each document by itself.
#[tokio::test]
async fn a_reindex_that_discards_a_required_routing_fails() {
    let source = routed("routing-from").await;
    let dest = index("routing-to", json!({"_routing": {"required": true}})).await;
    let body = json!({
        "source": {"index": source, "query": {"term": {"n": 0}}},
        "dest": {"index": dest, "routing": "discard"},
    });
    let (status, answer) = call("POST", "/_reindex", Some(&body.to_string())).await;
    delete_index_quietly(&source).await;
    delete_index_quietly(&dest).await;
    assert_eq!(status.as_u16(), 400, "{answer}");
    let failure = &answer["failures"][0];
    assert_eq!(failure["id"], "0", "{answer}");
    assert_eq!(
        failure["cause"]["type"], "routing_missing_exception",
        "{answer}"
    );
}

#[rstest]
#[case::sets_one(json!({"set": {"field": "_routing", "value": "r-{{n}}"}}), "", Some("r-1"))]
#[case::replaces_one(json!({"set": {"field": "_routing", "value": "r-{{n}}"}}), "?routing=z", Some("r-1"))]
#[case::reads_one(json!({"set": {"field": "_routing", "value": "{{_routing}}-2"}}), "?routing=z", Some("z-2"))]
#[case::removes_one(json!({"remove": {"field": "_routing"}}), "?routing=z", None)]
#[case::empties_one(json!({"set": {"field": "_routing", "value": ""}}), "?routing=z", None)]
#[case::leaves_one(json!({"set": {"field": "m", "value": 1}}), "?routing=z", Some("z"))]
#[tokio::test]
async fn a_pipeline_routes_a_document(
    #[case] processor: Value,
    #[case] parameters: &str,
    #[case] expected: Option<&str>,
) {
    let name = index("routing-pipeline", json!({})).await;
    let pipeline = format!("/_ingest/pipeline/{name}");
    let body = json!({"processors": [processor]}).to_string();
    ok("PUT", &pipeline, Some(&body)).await;
    let settings = json!({"index.default_pipeline": name}).to_string();
    ok("PUT", &format!("/{name}/_settings"), Some(&settings)).await;
    let path = format!("/{name}/_doc/one{parameters}");
    let (written, _) = call("PUT", &path, Some(r#"{"n":1}"#)).await;
    let bulk = format!(
        "{}\n{}\n",
        json!({"index": {"_index": name, "_id": "two"}}),
        json!({"n": 1})
    );
    let path = format!("/_bulk{parameters}");
    let items = ok("POST", &path, Some(&bulk)).await;
    ok("POST", &format!("/{name}/_refresh"), None).await;
    let found = documents(&name).await;
    let query = expected.map_or_else(String::new, |routing| format!("?routing={routing}"));
    let read = ok("GET", &format!("/{name}/_doc/one{query}"), None).await;
    delete_index_quietly(&name).await;
    ok("DELETE", &pipeline, None).await;
    assert_eq!(written.as_u16(), 201);
    assert_eq!(items["errors"], false, "{items}");
    assert_eq!(read["found"], true, "{read}");
    let shown =
        |id: &str| expected.map_or_else(|| id.to_owned(), |routing| format!("{id}:{routing}"));
    assert_eq!(found, [shown("one"), shown("two")]);
}
