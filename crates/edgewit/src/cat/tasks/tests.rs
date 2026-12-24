use axum::body::to_bytes;
use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::nothing("/_cat/tasks", "/_tasks?")]
#[case::of_the_table("/_cat/tasks?v&h=ip&s=ip&format=json", "/_tasks?")]
#[case::of_the_tasks(
    "/_cat/tasks?v&actions=*a%2Cb&nodes=n1&detailed&parent_task_id=x:1",
    "/_tasks?actions=*a%2Cb&nodes=n1&detailed&parent_task_id=x:1"
)]
fn the_other_nodes_are_asked_for_the_same_tasks(#[case] uri: &str, #[case] expected: &str) {
    assert_eq!(as_tasks(&uri.parse().unwrap()), expected);
}

#[tokio::test]
async fn every_task_of_every_node_is_a_row() {
    let task = |node: &str, id: u64, parent: Option<&str>| {
        let mut task = json!({
            "node": node, "id": id, "type": "transport", "action": "indices:data/write/bulk",
            "start_time_in_millis": 3_723_000, "running_time_in_nanos": 1_500_000,
            "description": "requests[2]", "headers": {},
        });
        if let Some(parent) = parent {
            task["parent_task_id"] = parent.into();
        }
        task
    };
    let by_node = json!({"nodes": {
        "abcdef": {"name": "one", "ip": "10.0.0.1:9300", "tasks": {
            "abcdef:10": task("abcdef", 10, None), "abcdef:9": task("abcdef", 9, None),
        }},
        "uvwxyz": {"name": "two", "ip": "[::1]:9300", "tasks": {"uvwxyz:1": task("uvwxyz", 1, Some("abcdef:9"))}},
    }});
    let query = |text: &str| -> Vec<(String, String)> {
        let pairs = text
            .split('&')
            .map(|pair| pair.split_once('=').unwrap_or((pair, "")));
        pairs
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect()
    };
    let table = async |text: &str| {
        let body = answer(&query(text), &by_node).unwrap().into_body();
        String::from_utf8(to_bytes(body, usize::MAX).await.unwrap().to_vec()).unwrap()
    };

    assert_eq!(
        table("detailed").await,
        "indices:data/write/bulk abcdef:9  -        transport 3723000 01:02:03 1.5ms 10.0.0.1 one requests[2]\n\
         indices:data/write/bulk abcdef:10 -        transport 3723000 01:02:03 1.5ms 10.0.0.1 one requests[2]\n\
         indices:data/write/bulk uvwxyz:1  abcdef:9 transport 3723000 01:02:03 1.5ms [::1]    two requests[2]\n"
    );
    assert_eq!(
        table("h=id,node_id,port,running_time_ns,running_time&s=id:desc&time=micros").await,
        "10 abcd 9300 1500000 1500\n9  abcd 9300 1500000 1500\n1  uvwx 9300 1500000 1500\n"
    );
}
