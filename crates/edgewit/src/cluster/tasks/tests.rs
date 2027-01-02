use std::collections::BTreeSet;

use edgewit_cluster::{
    Command,
    openraft::errors::{ClientWriteError, ForwardToLeader},
    state::CopyOf,
};
use rstest::rstest;

use super::{NOT_THE_MANAGER, Priority, Tasks, of_command, of_request, why};

#[rstest]
#[case::create_index("PUT", "/logs", Priority::Urgent, "create-index [logs], cause [api]")]
#[case::delete_index("DELETE", "/logs", Priority::Urgent, "delete-index [[logs]]")]
#[case::put_mapping("PUT", "/logs/_mapping", Priority::High, "put-mapping [logs]")]
#[case::update_settings("PUT", "/logs/_settings", Priority::Urgent, "update-settings [[logs]]")]
#[case::cluster_settings(
    "PUT",
    "/_cluster/settings",
    Priority::Immediate,
    "cluster_update_settings"
)]
#[case::reroute(
    "POST",
    "/_cluster/reroute",
    Priority::Immediate,
    "cluster_reroute (api)"
)]
#[case::aliases("POST", "/_aliases", Priority::Urgent, "index-aliases")]
#[case::alias_in_the_body("PUT", "/_alias", Priority::Urgent, "index-aliases")]
#[case::index_template(
    "PUT",
    "/_index_template/t",
    Priority::Urgent,
    "create-index-template-v2 [t], cause [api]"
)]
#[case::legacy_template(
    "PUT",
    "/_template/t",
    Priority::Urgent,
    "create-index-template [t], cause [api]"
)]
#[case::legacy_template_deletion(
    "DELETE",
    "/_template/t",
    Priority::Urgent,
    "remove-index-template [t]"
)]
#[case::put_script("PUT", "/_scripts/s/template", Priority::Normal, "put-script-s")]
#[case::delete_script("DELETE", "/_scripts/s", Priority::Normal, "delete-script-s")]
#[case::put_pipeline("PUT", "/_ingest/pipeline/p", Priority::Normal, "put-pipeline-p")]
#[case::put_search_pipeline(
    "PUT",
    "/_search/pipeline/p",
    Priority::Normal,
    "put-search-pipeline-p"
)]
#[case::delete_search_pipeline(
    "DELETE",
    "/_search/pipeline/p",
    Priority::Normal,
    "delete-search-pipeline-p"
)]
#[case::to_warm("POST", "/logs/_tier/warm", Priority::Urgent, "hot to warm tiering")]
#[case::to_hot("POST", "/logs/_tier/hot", Priority::Urgent, "warm to hot tiering")]
#[case::cancel("POST", "/_tier/_cancel/logs", Priority::Immediate, "cancel tiering")]
#[case::other("POST", "/logs/_close", Priority::Normal, "POST /logs/_close")]
fn a_request_is_named_as_opensearch_names_its_task(
    #[case] method: &str,
    #[case] path: &str,
    #[case] priority: Priority,
    #[case] source: &str,
) {
    assert_eq!(of_request(method, path), (priority, source.to_owned()));
}

#[rstest]
#[case::started(
    Command::InSync(CopyOf { uuid: "u".into(), shard: 2, node: "n".into(), term: 1 }),
    Priority::Urgent,
    "shard-started [u][2]"
)]
#[case::failed(
    Command::Stale(CopyOf { uuid: "u".into(), shard: 0, node: "n".into(), term: 1 }),
    Priority::High,
    "shard-failed [u][0]"
)]
#[case::left(Command::LiveAt { live: BTreeSet::new(), at: 0 }, Priority::Immediate, "node-left")]
#[case::clear_exclusions(
    Command::Exclude(BTreeSet::new()),
    Priority::Urgent,
    "clear-voting-config-exclusions"
)]
fn a_command_is_named_as_opensearch_names_its_task(
    #[case] command: Command,
    #[case] priority: Priority,
    #[case] source: &str,
) {
    assert_eq!(of_command(&command), (priority, source.to_owned()));
}

#[test]
fn running_tasks_come_first_then_by_priority_and_arrival() {
    let (tasks, _batches) = Tasks::new();
    let normal = tasks.track(Priority::Normal, "a".into());
    let urgent = tasks.track(Priority::Urgent, "b".into());
    let high = tasks.track(Priority::High, "c".into());
    let later_urgent = tasks.track(Priority::Urgent, "d".into());
    high.start();
    let order: Vec<(u64, bool)> = tasks
        .pending()
        .iter()
        .map(|task| (task.insert_order, task.executing))
        .collect();
    assert_eq!(order, [(3, true), (2, false), (4, false), (1, false)]);
    drop((normal, urgent, later_urgent));
    let left: Vec<String> = tasks
        .pending()
        .into_iter()
        .map(|task| task.source)
        .collect();
    assert_eq!(left, ["c"]);
    drop(high);
    assert!(tasks.pending().is_empty());
}

#[rstest]
#[case::refused(ClientWriteError::ForwardToLeader(ForwardToLeader::empty()), true)]
#[case::written_down_first(ClientWriteError::LogEntryDiscarded(ForwardToLeader::empty()), false)]
fn only_a_command_raft_never_wrote_down_may_be_sent_again(
    #[case] err: ClientWriteError<edgewit_cluster::TypeConfig>,
    #[case] again: bool,
) {
    assert_eq!(why(&err) == NOT_THE_MANAGER, again);
}
