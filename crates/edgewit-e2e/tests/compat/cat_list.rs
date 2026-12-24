//! `GET /_cat`, `GET /_cat/tasks` and `GET /_cat/thread_pool/{thread_pools}`.
//! <https://docs.opensearch.org/3.10/api-reference/cat/index/>

use reqwest::StatusCode;
use rstest::rstest;

use crate::{
    call::ok,
    index::{delete_index_quietly, unique_name},
    response::get,
};

async fn text(path: &str) -> (StatusCode, String) {
    let response = get(path).await;
    (response.status(), response.text().await.unwrap())
}

#[rstest]
#[case::bare("/_cat")]
#[case::slash("/_cat/")]
#[case::pretty("/_cat?pretty")]
#[case::json("/_cat?format=json")]
#[tokio::test]
async fn cat_lists_the_cat_apis(#[case] path: &str) {
    let (status, listed) = text(path).await;

    assert_eq!(status, StatusCode::OK);
    let mut lines = listed.lines();
    assert_eq!(lines.next(), Some("=^.^="));
    let mut paths: Vec<&str> = lines
        .filter(|path| !path.contains("pit_segments"))
        .collect();
    paths.sort_unstable();
    insta::assert_snapshot!("the_cat_apis", paths.join("\n"));
}

/// The first line of the text table `path` answers.
async fn header(path: &str) -> String {
    let (status, table) = text(path).await;
    assert_eq!(status, StatusCode::OK, "{table}");
    table.lines().next().unwrap_or_default().to_owned()
}

#[rstest]
#[case::no_task(
    "actions=none&v",
    "action task_id parent_task_id type start_time timestamp running_time ip node"
)]
#[case::detailed(
    "actions=none&v&detailed",
    "action task_id parent_task_id type start_time timestamp running_time ip node description"
)]
#[case::short_names(
    "actions=none&v&h=ac,ti,pti,ty,ts,ni,i,po,n,v,x",
    "ac ti pti ty ts ni i po n v x"
)]
#[case::other_nodes("nodes=nope&v&h=action", "action")]
#[case::parts_of_no_task("parent_task_id=x:1&v&h=action", "action")]
#[tokio::test]
async fn cat_tasks_shows_these_columns(#[case] query: &str, #[case] expected: &str) {
    assert_eq!(header(&format!("/_cat/tasks?{query}")).await, expected);
}

#[tokio::test]
async fn cat_tasks_lists_itself() {
    let columns = "action,task_id,parent_task_id,type,start_time,timestamp,running_time_ns,node_id,version,x_opaque_id";
    let path = format!("/_cat/tasks?format=json&actions=*monitor/tasks/lists&h={columns}");

    let rows = ok("GET", &path, None).await;

    // Another test may list the tasks at the same time.
    let row = &rows[0];
    assert_eq!(row["action"], "cluster:monitor/tasks/lists");
    assert_eq!(row["parent_task_id"], "-");
    assert_eq!(row["type"], "transport");
    assert_eq!(row["version"], "3.10.1");
    assert_eq!(row["x_opaque_id"], "-");
    let shown = |column: &str| row[column].as_str().unwrap().to_owned();
    let (node, number) = {
        let id = shown("task_id");
        let (node, number) = id.split_once(':').unwrap();
        (node.to_owned(), number.to_owned())
    };
    assert!(number.parse::<u64>().is_ok(), "{row}");
    assert!(node.starts_with(&shown("node_id")), "{row}");
    assert_eq!(shown("node_id").len(), 4, "{row}");
    let started: u64 = shown("start_time").parse().unwrap();
    let second = started / 1000 % 86_400;
    let time = format!(
        "{:02}:{:02}:{:02}",
        second / 3600,
        second / 60 % 60,
        second % 60
    );
    assert_eq!(shown("timestamp"), time);
    assert!(shown("running_time_ns").parse::<u64>().is_ok(), "{row}");
}

#[rstest]
#[case::brief("help", "cat_tasks_help")]
#[case::detailed("help&detailed", "cat_tasks_help_detailed")]
#[tokio::test]
async fn cat_tasks_explains_its_columns(#[case] query: &str, #[case] snapshot: &str) {
    let (status, help) = text(&format!("/_cat/tasks?{query}")).await;

    assert_eq!(status, StatusCode::OK);
    insta::assert_snapshot!(snapshot, help);
}

#[rstest]
#[case::list("/_cat?v", "request [/_cat] contains unrecognized parameter: [v]")]
#[case::unknown(
    "/_cat/tasks?group_by=none",
    "request [/_cat/tasks] contains unrecognized parameter: [group_by]"
)]
#[case::parent("/_cat/tasks?parent_task_id=x", "malformed task id x")]
#[case::parent_of_tasks("/_tasks?parent_task_id=x", "malformed task id x")]
#[case::parent_below_zero("/_tasks?parent_task_id=-1", "malformed task id -1")]
#[case::parent_number("/_tasks?parent_task_id=a:b", "malformed task id a:b")]
#[case::detailed(
    "/_cat/tasks?detailed=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[tokio::test]
async fn these_are_refused(#[case] path: &str, #[case] reason: &str) {
    let (status, body) = text(path).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        body["error"]["type"], "illegal_argument_exception",
        "{body}"
    );
    assert_eq!(body["error"]["reason"], reason);
}

#[rstest]
#[case::one("search", "search\n")]
#[case::pattern("refre*,get", "get\nrefresh\n")]
#[case::none("nope", "")]
#[case::all_is_no_name("_all", "")]
#[tokio::test]
async fn cat_thread_pool_shows_the_pools_it_names(#[case] names: &str, #[case] expected: &str) {
    let (status, shown) = text(&format!("/_cat/thread_pool/{names}?h=name")).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(shown, expected);
}

#[tokio::test]
async fn slashes_at_the_end_of_a_path_do_not_count() {
    let name = unique_name("trailing-slash");
    ok("PUT", &format!("/{name}/"), None).await;
    ok(
        "POST",
        &format!("/{name}/_bulk/?refresh=true"),
        Some("{\"index\":{}}\n{}\n"),
    )
    .await;

    let found = ok("GET", &format!("/{name}/_search/?size=1"), None).await;
    let health = ok("GET", "/_cluster/health//", None).await;

    delete_index_quietly(&name).await;
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
    assert!(health["status"].is_string(), "{health}");
}
