//! Points in time, `_reindex` and the by-query requests of a restricted user in a cluster (ADR 0243): each node applies
//! the user's roles to its own shards, whichever node the request came to.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{
    Cluster,
    secured::{assert_restricted, ids, login, people, secured},
};

async fn secured_people() -> (Cluster, usize) {
    let cluster = Cluster::start_as(secured, Some(login("admin"))).await;
    let coordinator = cluster.node("c1");
    people(&cluster, coordinator).await;
    (cluster, coordinator)
}

/// The answer to a POST of `body`, which has to be a 200.
async fn post(cluster: &Cluster, at: usize, path: &str, body: &Value) -> Value {
    let (status, answer) = cluster
        .call(at, Method::POST, path, Some(&body.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{path}: {answer}");
    answer
}

async fn status(cluster: &Cluster, at: usize, method: Method, path: &str, body: &Value) -> u16 {
    let (status, _) = cluster
        .call(at, method, path, Some(&body.to_string()))
        .await;
    status.as_u16()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_point_in_time_shows_each_user_what_the_roles_leave_on_every_node() {
    let (mut cluster, coordinator) = secured_people().await;
    let path = "/people/_search/point_in_time?keep_alive=1m";
    let opened = post(&cluster, coordinator, path, &json!({})).await;
    let id = &opened["pit_id"];
    let search = json!({
        "pit": {"id": id}, "sort": ["_shard_doc"],
        "aggs": {"owners": {"terms": {"field": "owner"}}, "ssn": {"terms": {"field": "ssn"}}}
    });
    let sort = json!({"pit": {"id": id}, "sort": ["note"]});
    let free = json!({ "pit_id": [id] });
    let pits = "/_search/point_in_time";

    for at in 0..cluster.nodes.len() {
        cluster.auth = Some(login("kirk"));
        let mine = post(&cluster, at, "/_search", &search).await;
        let sorted = post(&cluster, at, "/_search", &sort).await;
        cluster.auth = Some(login("uhura"));
        let searched = status(&cluster, at, Method::POST, "/_search", &search).await;
        let freed = status(&cluster, at, Method::DELETE, pits, &free).await;

        assert_eq!(ids(&mine["hits"]["hits"]), ["1", "3", "5"], "{mine}");
        for hit in mine["hits"]["hits"].as_array().expect("hits") {
            assert_restricted(&hit["_source"]);
        }
        let aggregations = &mine["aggregations"];
        let owners = json!([{"key": "kirk", "doc_count": 3}]);
        assert_eq!(aggregations["owners"]["buckets"], owners);
        assert_eq!(aggregations["ssn"]["buckets"], json!([]));
        let hits = sorted["hits"]["hits"].as_array().expect("hits");
        let notes: Vec<_> = hits.iter().map(|hit| hit["sort"][0].as_str()).collect();
        assert!(notes.len() == 3 && notes.is_sorted(), "{sorted}");
        for hit in hits {
            assert_eq!(hit["sort"][0], hit["_source"]["note"], "{sorted}");
            assert_restricted(&hit["_source"]);
        }
        assert_eq!((searched, freed), (403, 403));
    }
    cluster.auth = Some(login("admin"));
    let all = post(&cluster, 0, "/_search", &search).await;
    assert_eq!(all["hits"]["total"]["value"], 6, "{all}");
    cluster.auth = Some(login("kirk"));
    let freed = status(&cluster, 0, Method::DELETE, pits, &free).await;
    let after = status(&cluster, 0, Method::POST, "/_search", &search).await;
    assert_eq!((freed, after), (200, 404));
}

#[tokio::test(flavor = "multi_thread")]
async fn documents_are_copied_updated_and_deleted_only_as_the_roles_leave_them() {
    let (mut cluster, at) = secured_people().await;
    let every = json!({"query": {"match_all": {}}});
    let copy = json!({"source": {"index": "people"}, "dest": {"index": "copies-1"}});

    cluster.auth = Some(login("scotty"));
    let copied = post(&cluster, at, "/_reindex?refresh=true", &copy).await;
    let updated = post(
        &cluster,
        at,
        "/people/_update_by_query?refresh=true",
        &json!({}),
    )
    .await;
    let deleted = post(
        &cluster,
        at,
        "/people/_delete_by_query?refresh=true",
        &every,
    )
    .await;
    cluster.auth = Some(login("admin"));
    let written = cluster.get(at, "/copies-1/_search").await;
    let left = cluster.get(at, "/people/_search?version=true").await;

    assert_eq!(copied["created"], 3, "{copied}");
    assert_eq!(updated["updated"], 3, "{updated}");
    assert_eq!(deleted["deleted"], 3, "{deleted}");
    assert_eq!(ids(&written["hits"]["hits"]), ["1", "3", "5"]);
    assert_eq!(ids(&left["hits"]["hits"]), ["2", "4", "6"]);
    for hit in left["hits"]["hits"].as_array().expect("hits") {
        assert_eq!(hit["_version"], 1, "{hit}");
    }
}

/// Every node groups by the masks, and what it is asked about a group's hits names the mask, not the value (ADR 0521).
#[tokio::test(flavor = "multi_thread")]
async fn groups_and_scripts_read_masks_on_every_node() {
    let (mut cluster, coordinator) = secured_people().await;
    cluster.auth = Some(login("kirk"));
    let hits = json!({"hits": {"top_hits": {"size": 5}}});
    let search = json!({
        "sort": ["note"],
        "collapse": {"field": "note", "inner_hits": {"name": "all"}},
        "script_fields": {"read": {"script": "doc['note'].value"}},
        "aggs": {"notes": {"terms": {"field": "note", "order": {"_key": "asc"}}, "aggs": hits}},
    });

    let found = post(&cluster, coordinator, "/people/_search", &search).await;

    let shown = found["hits"]["hits"].as_array().expect("hits");
    let buckets = found["aggregations"]["notes"]["buckets"]
        .as_array()
        .expect("buckets");
    assert_eq!((shown.len(), buckets.len()), (3, 3), "{found}");
    for (hit, bucket) in shown.iter().zip(buckets) {
        let mask = &hit["sort"][0];
        assert_eq!(&hit["fields"]["note"][0], mask, "{found}");
        assert_eq!(&hit["fields"]["read"][0], mask, "{found}");
        assert_eq!(&bucket["key"], mask, "{found}");
        let own = ids(&json!([hit]));
        assert_eq!(ids(&hit["inner_hits"]["all"]["hits"]["hits"]), own);
        assert_eq!(ids(&bucket["hits"]["hits"]["hits"]), own);
    }
    assert!(!found.to_string().contains("note-"), "{found}");
}

/// A document that the roles hide is not there, whichever node is asked about it (ADR 0521).
#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_document_is_neither_explained_nor_taken_apart() {
    let (mut cluster, _) = secured_people().await;
    cluster.auth = Some(login("kirk"));
    let every = json!({"query": {"match_all": {}}});
    for node in 0..cluster.nodes.len() {
        let explained = post(&cluster, node, "/people/_explain/1", &every).await;
        let hidden = status(&cluster, node, Method::POST, "/people/_explain/2", &every).await;
        let words = cluster
            .get(node, "/people/_termvectors/1?fields=owner,ssn,note")
            .await;
        let none = cluster
            .get(node, "/people/_termvectors/2?fields=owner")
            .await;

        assert_eq!(
            (&explained["matched"], hidden),
            (&json!(true), 404),
            "{explained}"
        );
        assert_eq!(
            (&words["found"], &none["found"]),
            (&json!(true), &json!(false)),
            "{words}"
        );
        let words = words["term_vectors"].as_object().expect("fields");
        assert_eq!(words["owner"]["terms"]["kirk"]["term_freq"], 1);
        assert!(!words.contains_key("ssn"), "{words:?}");
        assert!(!format!("{words:?}").contains("note-"), "{words:?}");
    }
}
