//! What every `_cat` API shares: sorting with `s`, short names and patterns in `h`, how columns line up, and `help`.
//! <https://docs.opensearch.org/3.10/api-reference/cat/index/#common-url-parameters>

use std::collections::BTreeMap;

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, unique_name},
    response::get,
};

async fn text(path: &str) -> String {
    let response = get(path).await;
    assert_eq!(response.status(), StatusCode::OK, "{path}");
    response.text().await.unwrap()
}

/// Indices `<prefix>-a` with 2 documents, `-b` with 12, `-c` with 2, and the closed `-d`. Answers the prefix.
async fn indices() -> String {
    let prefix = unique_name("cat-tables");
    let settings = json!({"settings": {"number_of_replicas": 0}}).to_string();
    for (suffix, documents) in [("b", 12), ("a", 2), ("c", 2), ("d", 0)] {
        let index = format!("/{prefix}-{suffix}");
        ok("PUT", &index, Some(&settings)).await;
        if documents > 0 {
            let lines = "{\"index\":{}}\n{\"n\":1}\n".repeat(documents);
            let path = format!("{index}/_bulk?refresh=true");
            assert_eq!(ok("POST", &path, Some(&lines)).await["errors"], false);
        }
    }
    ok("POST", &format!("/{prefix}-d/_close"), None).await;
    prefix
}

async fn delete(prefix: &str) {
    for suffix in ["a", "b", "c", "d"] {
        delete_index_quietly(&format!("{prefix}-{suffix}")).await;
    }
}

#[tokio::test]
async fn rows_are_sorted_by_the_columns_s_names() {
    let prefix = indices().await;
    let mut answers = Vec::new();
    for (sort, expected) in [
        ("index:asc", "abcd"),
        ("index:desc", "dcba"),
        ("docs.count,index", "dacb"),
        ("docs.count:desc,index:desc", "bcad"),
        ("dc:desc,i", "bacd"),
        ("status,docs.count,index:desc", "dcab"),
        ("creation.date", "bacd"),
        ("cds:desc", "dcab"),
        ("i,", "abcd"),
    ] {
        let path = format!("/_cat/indices/{prefix}-*?expand_wildcards=all&h=index&s={sort}");
        let names: String = text(&path)
            .await
            .lines()
            .map(|line| line.trim_end().rsplit('-').next().unwrap().to_owned())
            .collect();
        answers.push((sort, names, expected));
    }
    delete(&prefix).await;
    for (sort, names, expected) in answers {
        assert_eq!(names, expected, "s={sort}");
    }
}

#[rstest]
#[case::column("nope", "nope")]
#[case::descending("nope:desc", "nope")]
#[case::order("index:up", "index:up")]
#[case::two_orders("index:asc:desc", "index:asc")]
#[case::pattern("doc*", "doc*")]
#[tokio::test]
async fn an_unknown_sort_key_is_refused(#[case] sort: &str, #[case] key: &str) {
    let response = get(&format!("/_cat/indices?s={sort}")).await;
    let status = response.status();
    let answer: Value = response.json().await.unwrap();
    let cause = json!({
        "type": "unsupported_operation_exception",
        "reason": format!("Unable to sort by unknown sort key `{key}`"),
    });
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(answer["error"]["root_cause"], json!([cause]));
    assert_eq!(answer["error"]["type"], cause["type"]);
    assert_eq!(answer["error"]["reason"], cause["reason"]);
}

#[tokio::test]
async fn columns_line_up_under_the_names_h_gives() {
    let prefix = indices().await;
    let ask = async |query: &str| {
        let path = format!("/_cat/indices/{prefix}-*?expand_wildcards=all&s=index&{query}");
        text(&path).await.replace(&prefix, "x")
    };

    let short = ask("v&h=docs.count,p,status,i").await;
    let right = ask("v&h=s,pri,dc").await;
    let patterns = ask("v&h=docs.d*,status,docs.c*,docs.count").await;
    let bare = ask("h=dc").await;
    let rows = ask("format=json&h=i,dc").await;

    delete(&prefix).await;
    assert_eq!(
        short,
        "docs.count p status i\n         2 1 open   x-a\n        12 1 open   x-b\n         2 1 open   x-c\n           1 close  x-d\n"
    );
    assert_eq!(
        right,
        "s     pri dc\nopen    1  2\nopen    1 12\nopen    1  2\nclose   1   \n"
    );
    assert_eq!(
        patterns,
        "docs.deleted status docs.count\n           0 open            2\n           0 open           12\n           0 open            2\n             close            \n"
    );
    assert_eq!(bare, " 2\n12\n 2\n  \n");
    let rows: Value = serde_json::from_str(&rows).unwrap();
    assert_eq!(rows[1], json!({"i": "x-b", "dc": "12"}));
    assert_eq!(rows[3], json!({"i": "x-d", "dc": null}));
}

#[tokio::test]
async fn figures_of_shards_end_at_the_right() {
    let prefix = indices().await;
    let shards = text(&format!(
        "/_cat/shards/{prefix}-a,{prefix}-b?v&s=docs:desc&h=index,shard,prirep,state,docs"
    ))
    .await;
    let count = text(&format!("/_cat/count/{prefix}-a?v&h=dc,count")).await;
    delete(&prefix).await;
    let shards = shards.replace(&prefix, "x");
    let (header, rows) = shards.split_once('\n').unwrap();
    let header: Vec<&str> = header.split_whitespace().collect();
    assert_eq!(header, ["index", "shard", "prirep", "state", "docs"]);
    assert_eq!(
        rows,
        "x-b 0     p      STARTED   12\nx-a 0     p      STARTED    2\n"
    );
    assert_eq!(count, "dc count\n2  2\n");
}

/// The columns Edgewit has, with OpenSearch's short names and descriptions.
#[rstest]
#[case::indices(
    "indices",
    "health status index uuid pri rep docs.count docs.deleted creation.date creation.date.string store.size pri.store.size"
)]
#[case::health(
    "health",
    "epoch timestamp cluster status node.total node.data discovered_cluster_manager shards pri relo init unassign pending_tasks max_task_wait_time active_shards_percent"
)]
#[case::nodes(
    "nodes",
    "id ip heap.percent ram.percent cpu load_1m load_5m load_15m node.role node.roles cluster_manager name"
)]
#[case::shards("shards", "index shard prirep state docs store ip id node")]
#[case::count("count", "epoch timestamp count")]
#[case::aliases(
    "aliases",
    "alias index filter routing.index routing.search is_write_index"
)]
#[case::cluster_manager("cluster_manager", "id host ip node")]
#[case::pending_tasks("pending_tasks", "insertOrder timeInQueue priority source")]
#[case::thread_pool("thread_pool", "node_name name active queue rejected")]
#[case::repositories("repositories", "id type")]
#[case::snapshots(
    "snapshots",
    "id status start_epoch start_time end_epoch end_time duration indices successful_shards failed_shards total_shards"
)]
#[case::allocation(
    "allocation",
    "shards disk.indices disk.used disk.avail disk.total disk.percent host ip node"
)]
#[case::nodeattrs("nodeattrs", "node id host ip port attr value")]
#[case::fielddata("fielddata", "id host ip node field size")]
#[case::segments(
    "segments",
    "index shard prirep ip segment generation docs.count docs.deleted size size.memory committed searchable version compound"
)]
#[case::recovery(
    "recovery",
    "index shard time type stage source_host source_node target_host target_node repository snapshot files files_recovered files_percent files_total bytes bytes_recovered bytes_percent bytes_total translog_ops translog_ops_recovered translog_ops_percent"
)]
#[case::segment_replication(
    "segment_replication",
    "shardId target_node target_host checkpoints_behind bytes_behind current_lag last_completed_lag rejected_requests"
)]
#[case::templates("templates", "name index_patterns order version composed_of")]
#[case::plugins("plugins", "name component version")]
#[tokio::test]
async fn help_explains_the_columns(#[case] api: &str, #[case] columns: &str) {
    let help = text(&format!("/_cat/{api}?help")).await;
    let lines: BTreeMap<String, Vec<String>> = help
        .lines()
        .map(|line| {
            let mut cells = line.splitn(3, '|').map(|cell| cell.trim().to_owned());
            (cells.next().unwrap(), cells.collect())
        })
        .collect();
    let known: BTreeMap<&str, Option<&Vec<String>>> = columns
        .split(' ')
        .map(|column| (column, lines.get(column)))
        .collect();
    let mut settings = insta::Settings::clone_current();
    settings.set_snapshot_suffix(api);
    settings.bind(|| assert_json_snapshot!("help_explains_the_columns", known));
}

#[tokio::test]
async fn snapshots_need_a_repository() {
    let response = get("/_cat/snapshots").await;
    let status = response.status();
    let answer: Value = response.json().await.unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["error"]["type"],
        "action_request_validation_exception"
    );
    assert_eq!(
        answer["error"]["reason"],
        "Validation Failed: 1: repository is missing;"
    );
}
