//! `stats` of a search: the groups that `_stats` counts it in, as OpenSearch 3.10.1 does.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/stats/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// How many searches of the index each of the groups that `asked` names has.
async fn counted(name: &str, asked: &str) -> Value {
    let path = format!("/{name}/_stats/search?groups={asked}");
    let stats = ok("GET", &path, None).await;
    let search = &stats["_all"]["total"]["search"];
    let Some(groups) = search.get("groups") else {
        return "no groups".into();
    };
    let groups = groups.as_object().unwrap().iter();
    groups
        .map(|(name, group)| {
            assert_eq!(group["query_total"], group["fetch_total"]);
            (name.clone(), group["query_total"].clone())
        })
        .collect()
}

#[tokio::test]
async fn searches_count_in_the_groups_that_they_name() {
    let name = unique_name("search-groups");
    put_index(
        &name,
        Some(&json!({"settings": {"number_of_shards": 1, "number_of_replicas": 0}})),
    )
    .await;
    call("PUT", &format!("/{name}/_doc/1?refresh=true"), Some("{}")).await;
    for (url, stats) in [
        ("", json!(["shop", "site"])),
        ("", json!(["shop", "shop"])),
        ("", json!([])),
        ("?stats=first,second", json!(["replaced"])),
    ] {
        let body = json!({ "stats": stats }).to_string();
        ok("POST", &format!("/{name}/_search{url}"), Some(&body)).await;
    }
    let mut out = Vec::new();
    for asked in [
        "_all",
        "shop",
        "s*",
        "none",
        "first,none,si*",
        "none,_all",
        "",
    ] {
        out.push(json!({ asked: counted(&name, asked).await }));
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(out);
}

#[tokio::test]
async fn groups_that_are_no_list_of_texts() {
    let name = unique_name("search-groups");
    put_index(&name, None).await;
    let mut out = Vec::new();
    for stats in [
        json!("a"),
        json!(1),
        json!(null),
        json!({"a": 1}),
        json!(["a", 1]),
        json!([["a"]]),
    ] {
        let body = json!({ "stats": stats }).to_string();
        let (status, answer) = call("POST", &format!("/{name}/_search"), Some(&body)).await;
        assert_eq!(status, 400);
        out.push(format!("{stats}: {}", answer["error"]));
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(out);
}
