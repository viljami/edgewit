//! Which permission each endpoint needs.

use rstest::rstest;

use super::{Access, Body, Required, UNCLASSIFIED, classify, percent_decode};

mod aliases;
mod every_index;
mod flow;
mod nodes;
mod workload;

pub fn cluster(actions: &[&'static str]) -> Access {
    Access::Check(Required {
        cluster: actions.to_vec(),
        ..Required::default()
    })
}

pub fn index(action: &'static str, expression: &str, creates: bool) -> Access {
    Access::Check(Required {
        indices: vec![(action, expression.to_owned())],
        creates,
        ..Required::default()
    })
}

fn async_search(expression: &str) -> Access {
    Access::Check(Required {
        cluster: vec!["cluster:admin/opendistro/asynchronous_search/submit"],
        indices: vec![("indices:data/read/search", expression.to_owned())],
        ..Required::default()
    })
}

/// A resize needs its permission on both indices.
fn resize() -> Access {
    let on = |name: &str| ("indices:admin/resize", name.to_owned());
    Access::Check(Required {
        indices: vec![on("logs"), on("copy")],
        ..Required::default()
    })
}

#[rstest]
#[case::root("GET", "/", cluster(&["cluster:monitor/main"]))]
#[case::health("GET", "/_cluster/health", cluster(&["cluster:monitor/health"]))]
#[case::prometheus("GET", "/_prometheus/metrics", cluster(&["cluster:monitor/prometheus/metrics"]))]
#[case::head_root("HEAD", "/", cluster(&["cluster:monitor/main"]))]
#[case::search(
    "POST",
    "/logs-*/_search",
    index("indices:data/read/search", "logs-*", false)
)]
#[case::rank_eval(
    "GET",
    "/logs/_rank_eval",
    index("indices:data/read/rank_eval", "logs", false)
)]
#[case::search_template(
    "GET",
    "/logs/_search/template",
    index("indices:data/read/search/template", "logs", false)
)]
#[case::msearch_template("POST", "/_msearch/template", cluster(&["indices:data/read/msearch/template"]))]
#[case::index_msearch_template("POST", "/logs/_msearch/template", cluster(&["indices:data/read/msearch/template"]))]
#[case::render_template("POST", "/_render/template", cluster(&["indices:data/read/search/template/render"]))]
#[case::render_script("GET", "/_render/template/s", cluster(&["indices:data/read/search/template/render"]))]
#[case::get_search_pipelines("GET", "/_search/pipeline", cluster(&["cluster:admin/search/pipeline/get"]))]
#[case::get_search_pipeline("GET", "/_search/pipeline/p", cluster(&["cluster:admin/search/pipeline/get"]))]
#[case::put_search_pipeline("PUT", "/_search/pipeline/p", cluster(&["cluster:admin/search/pipeline/put"]))]
#[case::delete_search_pipeline("DELETE", "/_search/pipeline/p", cluster(&["cluster:admin/search/pipeline/delete"]))]
#[case::script_languages("GET", "/_script_language", cluster(&["cluster:admin/script_language/get"]))]
#[case::script_contexts("GET", "/_script_context", cluster(&["cluster:admin/script_context/get"]))]
#[case::get_script("GET", "/_scripts/s", cluster(&["cluster:admin/script/get"]))]
#[case::put_script("PUT", "/_scripts/s", cluster(&["cluster:admin/script/put"]))]
#[case::post_script("POST", "/_scripts/s/template", cluster(&["cluster:admin/script/put"]))]
#[case::delete_script("DELETE", "/_scripts/s", cluster(&["cluster:admin/script/delete"]))]
#[case::count(
    "GET",
    "/logs/_count",
    index("indices:data/read/search", "logs", false)
)]
#[case::get_doc("GET", "/logs/_doc/1", index("indices:data/read/get", "logs", false))]
#[case::index_doc("PUT", "/logs/_doc/1", index("indices:data/write/index", "logs", true))]
#[case::auto_id("POST", "/logs/_doc", index("indices:data/write/index", "logs", true))]
#[case::delete_doc(
    "DELETE",
    "/logs/_doc/1",
    index("indices:data/write/delete", "logs", false)
)]
#[case::update(
    "POST",
    "/logs/_update/1",
    index("indices:data/write/update", "logs", true)
)]
#[case::create_index("PUT", "/logs", index("indices:admin/create", "logs", false))]
#[case::delete_index("DELETE", "/logs", index("indices:admin/delete", "logs", false))]
#[case::get_index("GET", "/logs", index("indices:admin/get", "logs", false))]
#[case::put_mapping(
    "PUT",
    "/logs/_mapping",
    index("indices:admin/mapping/put", "logs", false)
)]
#[case::get_mapping("GET", "/_mapping", index("indices:admin/mappings/get", "*", false))]
#[case::field_mapping(
    "GET",
    "/logs/_mapping/field/a",
    index("indices:admin/mappings/fields/get", "logs", false)
)]
#[case::field_mapping_of_every_index(
    "GET",
    "/_mapping/field/a",
    index("indices:admin/mappings/fields/get", "*", false)
)]
#[case::cat_indices("GET", "/_cat/indices", index("indices:monitor/stats", "*", false))]
#[case::cat_list("GET", "/_cat", cluster(&[]))]
#[case::upgrade("POST", "/_upgrade", index("indices:admin/upgrade", "*", false))]
#[case::upgrade_of_an_index(
    "POST",
    "/logs/_upgrade",
    index("indices:admin/upgrade", "logs", false)
)]
#[case::upgrade_status("GET", "/_upgrade", index("indices:monitor/upgrade", "*", false))]
#[case::upgrade_status_of_an_index(
    "GET",
    "/logs/_upgrade",
    index("indices:monitor/upgrade", "logs", false)
)]
#[case::cat_tasks("GET", "/_cat/tasks", cluster(&["cluster:monitor/tasks/lists"]))]
#[case::segments(
    "GET",
    "/logs/_segments",
    index("indices:monitor/segments", "logs", false)
)]
#[case::shard_stores(
    "GET",
    "/logs/_shard_stores",
    index("indices:monitor/shard_stores", "logs", false)
)]
#[case::search_shards(
    "POST",
    "/logs/_search_shards",
    index("indices:admin/shards/search_shards", "logs", false)
)]
#[case::source(
    "HEAD",
    "/logs/_source/1",
    index("indices:data/read/get", "logs", false)
)]
#[case::cat_health("GET", "/_cat/health", cluster(&["cluster:monitor/health"]))]
#[case::cat_segments(
    "GET",
    "/_cat/segments/logs",
    index("indices:monitor/segments", "logs", false)
)]
#[case::cat_segment_replication(
    "GET",
    "/_cat/segment_replication/logs",
    index("indices:monitor/segment_replication", "logs", false)
)]
#[case::cat_recovery("GET", "/_cat/recovery", index("indices:monitor/recovery", "*", false))]
#[case::recovery("GET", "/_recovery", index("indices:monitor/recovery", "*", false))]
#[case::index_recovery(
    "GET",
    "/logs/_recovery",
    index("indices:monitor/recovery", "logs", false)
)]
#[case::cluster_stats("GET", "/_cluster/stats/os/nodes/n1", cluster(&["cluster:monitor/stats"]))]
#[case::cat_nodeattrs("GET", "/_cat/nodeattrs", cluster(&["cluster:monitor/state", "cluster:monitor/nodes/info"]))]
#[case::cat_fielddata("GET", "/_cat/fielddata/a", cluster(&["cluster:monitor/nodes/stats"]))]
#[case::cat_allocation("GET", "/_cat/allocation/n1", cluster(&["cluster:monitor/state", "cluster:monitor/nodes/stats"]))]
#[case::cluster_state("GET", "/_cluster/state/metadata/logs", cluster(&["cluster:monitor/state"]))]
#[case::cat_snapshots("GET", "/_cat/snapshots/r1", cluster(&["cluster:admin/snapshot/get"]))]
#[case::deployments("GET", "/_cluster/deployment", cluster(&["cluster:monitor/deployment/get"]))]
#[case::a_deployment("GET", "/_cluster/deployment/a", cluster(&["cluster:monitor/deployment/get"]))]
#[case::drain_nodes("POST", "/_cluster/deployment/a/drain", cluster(&["cluster:admin/deployment/transition"]))]
#[case::take_a_zone_out("PUT", "/_cluster/decommission/awareness/zone/a", cluster(&["cluster:admin/decommission/awareness/put"]))]
#[case::read_the_status("GET", "/_cluster/decommission/awareness/zone/_status", cluster(&["cluster:admin/decommission/awareness/get"]))]
#[case::bring_a_zone_back("DELETE", "/_cluster/decommission/awareness", cluster(&["cluster:admin/decommission/awareness/delete"]))]
#[case::weigh("PUT", "/_cluster/routing/awareness/zone/weights", cluster(&["cluster:admin/routing/awareness/weights/put"]))]
#[case::read_weights("GET", "/_cluster/routing/awareness/zone/weights", cluster(&["cluster:admin/routing/awareness/weights/get"]))]
#[case::clear_weights("DELETE", "/_cluster/routing/awareness/weights", cluster(&["cluster:admin/routing/awareness/weights/delete"]))]
#[case::stream("POST", "/_bulk/stream", cluster(&["indices:data/write/bulk"]))]
#[case::stream_to_an_index("PUT", "/logs/_bulk/stream", cluster(&["indices:data/write/bulk"]))]
#[case::cluster_settings("PUT", "/_cluster/settings", cluster(&["cluster:admin/settings/update"]))]
#[case::nodes_stats("GET", "/_nodes/n1/stats/jvm", cluster(&["cluster:monitor/nodes/stats"]))]
#[case::template("PUT", "/_index_template/t", cluster(&["indices:admin/index_template/put"]))]
#[case::simulated_index("POST", "/_index_template/_simulate_index/a", cluster(&["indices:admin/index_template/simulate_index"]))]
#[case::simulated_template("POST", "/_index_template/_simulate/t", cluster(&["indices:admin/index_template/simulate"]))]
#[case::simulated_body("POST", "/_index_template/_simulate", cluster(&["indices:admin/index_template/simulate"]))]
#[case::legacy_template("PUT", "/_template/t", cluster(&["indices:admin/template/put"]))]
#[case::delete_legacy_template("DELETE", "/_template/t", cluster(&["indices:admin/template/delete"]))]
#[case::snapshot("PUT", "/_snapshot/repo/snap", cluster(&["cluster:admin/snapshot/create"]))]
#[case::snapshot_status("GET", "/_snapshot/repo/snap/_status", cluster(&["cluster:admin/snapshot/status"]))]
#[case::running_snapshots("GET", "/_snapshot/_status", cluster(&["cluster:admin/snapshot/status"]))]
#[case::snapshot_clone("PUT", "/_snapshot/repo/snap/_clone/copy", cluster(&["cluster:admin/snapshot/clone"]))]
#[case::repository_verify("POST", "/_snapshot/repo/_verify", cluster(&["cluster:admin/repository/verify"]))]
#[case::repository_cleanup("POST", "/_snapshot/repo/_cleanup", cluster(&["cluster:admin/repository/_cleanup"]))]
#[case::async_search(
    "POST",
    "/logs-*/_plugins/_asynchronous_search",
    async_search("logs-*")
)]
#[case::async_search_of_all("POST", "/_plugins/_asynchronous_search", async_search("*"))]
#[case::async_search_get("GET", "/_plugins/_asynchronous_search/x", cluster(&["cluster:admin/opendistro/asynchronous_search/get"]))]
#[case::async_search_delete("DELETE", "/_plugins/_asynchronous_search/x", cluster(&["cluster:admin/opendistro/asynchronous_search/delete"]))]
#[case::async_search_stats("GET", "/_plugins/_asynchronous_search/stats", cluster(&["cluster:admin/opendistro/asynchronous_search/stats"]))]
#[case::async_search_stats_of("GET", "/_plugins/_asynchronous_search/_nodes/n1/stats", cluster(&["cluster:admin/opendistro/asynchronous_search/stats"]))]
#[case::async_search_unknown("GET", "/_plugins/_asynchronous_search/x/y", cluster(&[UNCLASSIFIED]))]
#[case::ism_simulate("POST", "/_plugins/_ism/simulate", cluster(&["cluster:admin/opendistro/ism/policy/simulate"]))]
#[case::ism_change("POST", "/_plugins/_ism/change_policy/logs", cluster(&["cluster:admin/opendistro/ism/managedindex/change"]))]
#[case::ism_retry("POST", "/_plugins/_ism/retry/logs", cluster(&["cluster:admin/opendistro/ism/managedindex/retry"]))]
#[case::ism_policy("PUT", "/_plugins/_ism/policies/p", cluster(&["cluster:admin/opendistro/ism/policy/write"]))]
#[case::sm_list("GET", "/_plugins/_sm/policies", cluster(&["cluster:admin/opensearch/snapshot_management/policy/search"]))]
#[case::sm_create("POST", "/_plugins/_sm/policies/p", cluster(&["cluster:admin/opensearch/snapshot_management/policy/write"]))]
#[case::sm_explain("GET", "/_plugins/_sm/policies/p/_explain", cluster(&["cluster:admin/opensearch/snapshot_management/policy/explain"]))]
#[case::replication_start(
    "PUT",
    "/_plugins/_replication/copy/_start",
    index("indices:admin/plugins/replication/index/start", "copy", false)
)]
#[case::replication_status(
    "GET",
    "/_plugins/_replication/copy/_status",
    index("indices:admin/plugins/replication/index/status_check", "copy", false)
)]
#[case::replication_update(
    "PUT",
    "/_plugins/_replication/copy/_update",
    index("indices:admin/plugins/replication/index/update", "copy", false)
)]
#[case::autofollow_add("POST", "/_plugins/_replication/_autofollow", cluster(&["cluster:admin/plugins/replication/autofollow/update"]))]
#[case::autofollow_stats("GET", "/_plugins/_replication/autofollow_stats", cluster(&["indices:admin/plugins/replication/autofollow/stats"]))]
#[case::follower_stats("GET", "/_plugins/_replication/follower_stats", cluster(&["indices:admin/plugins/replication/follower/stats"]))]
#[case::leader_stats("GET", "/_plugins/_replication/leader_stats", cluster(&["indices:admin/plugins/replication/index/stats"]))]
#[case::forwards("GET", "/_edgewit/_forward", cluster(&["cluster:admin/edgewit/forward/get"]))]
#[case::forward_put("PUT", "/_edgewit/_forward/up", cluster(&["cluster:admin/edgewit/forward/put"]))]
#[case::forward_pause("POST", "/_edgewit/_forward/up/_pause", cluster(&["cluster:admin/edgewit/forward/pause"]))]
#[case::forward_resume("POST", "/_edgewit/_forward/up/_resume", cluster(&["cluster:admin/edgewit/forward/resume"]))]
#[case::forward_delete("DELETE", "/_edgewit/_forward/up", cluster(&["cluster:admin/edgewit/forward/delete"]))]
#[case::connector_create("POST", "/_plugins/_ml/connectors/_create", cluster(&["cluster:admin/opensearch/ml/create_connector"]))]
#[case::connector_search("GET", "/_plugins/_ml/connectors/_search", cluster(&["cluster:admin/opensearch/ml/connectors/search"]))]
#[case::connector_get("GET", "/_plugins/_ml/connectors/a", cluster(&["cluster:admin/opensearch/ml/connectors/get"]))]
#[case::connector_update("PUT", "/_plugins/_ml/connectors/a", cluster(&["cluster:admin/opensearch/ml/connectors/update"]))]
#[case::connector_delete("DELETE", "/_plugins/_ml/connectors/a", cluster(&["cluster:admin/opensearch/ml/connectors/delete"]))]
#[case::model_register("POST", "/_plugins/_ml/models/_register", cluster(&["cluster:admin/opensearch/ml/register_model"]))]
#[case::model_search("POST", "/_plugins/_ml/models/_search", cluster(&["cluster:admin/opensearch/ml/models/search"]))]
#[case::model_get("GET", "/_plugins/_ml/models/a", cluster(&["cluster:admin/opensearch/ml/models/get"]))]
#[case::model_update("PUT", "/_plugins/_ml/models/a", cluster(&["cluster:admin/opensearch/ml/models/update"]))]
#[case::model_delete("DELETE", "/_plugins/_ml/models/a", cluster(&["cluster:admin/opensearch/ml/models/delete"]))]
#[case::model_deploy("POST", "/_plugins/_ml/models/a/_deploy", cluster(&["cluster:admin/opensearch/ml/deploy_model"]))]
#[case::model_undeploy("POST", "/_plugins/_ml/models/a/_undeploy", cluster(&["cluster:admin/opensearch/ml/undeploy_models"]))]
#[case::models_undeploy("POST", "/_plugins/_ml/models/_undeploy", cluster(&["cluster:admin/opensearch/ml/undeploy_models"]))]
#[case::model_upload("POST", "/_plugins/_ml/models/_upload", cluster(&["cluster:admin/opensearch/ml/register_model"]))]
#[case::model_load("POST", "/_plugins/_ml/models/a/_load", cluster(&["cluster:admin/opensearch/ml/deploy_model"]))]
#[case::model_unload("POST", "/_plugins/_ml/models/a/_unload", cluster(&["cluster:admin/opensearch/ml/undeploy_models"]))]
#[case::models_unload("POST", "/_plugins/_ml/models/_unload", cluster(&["cluster:admin/opensearch/ml/undeploy_models"]))]
#[case::model_called_stats("GET", "/_plugins/_ml/models/stats", cluster(&["cluster:admin/opensearch/ml/models/get"]))]
#[case::model_stats("GET", "/_plugins/_ml/stats", cluster(&["cluster:admin/opensearch/ml/stats/nodes"]))]
#[case::model_stat("GET", "/_plugins/_ml/stats/a", cluster(&["cluster:admin/opensearch/ml/stats/nodes"]))]
#[case::model_stats_of_a_node("GET", "/_plugins/_ml/n/stats", cluster(&["cluster:admin/opensearch/ml/stats/nodes"]))]
#[case::model_stat_of_a_node("GET", "/_plugins/_ml/n/stats/a", cluster(&["cluster:admin/opensearch/ml/stats/nodes"]))]
#[case::model_profile("GET", "/_plugins/_ml/profile/models/a", cluster(&["cluster:admin/opensearch/ml/profile/nodes"]))]
#[case::memory_session("POST", "/_plugins/_ml/memory_containers/a/memories/sessions", cluster(&["cluster:admin/opensearch/ml/memory_containers/sessions/create"]))]
#[case::model_announce("POST", "/_plugins/_ml/models/_register_meta", cluster(&["cluster:admin/opensearch/ml/register_model_meta"]))]
#[case::model_announce_old("POST", "/_plugins/_ml/models/meta", cluster(&["cluster:admin/opensearch/ml/register_model_meta"]))]
#[case::model_chunk("POST", "/_plugins/_ml/models/a/upload_chunk/0", cluster(&["cluster:admin/opensearch/ml/upload_model_chunk"]))]
#[case::model_chunk_old("POST", "/_plugins/_ml/models/a/chunk/0", cluster(&["cluster:admin/opensearch/ml/upload_model_chunk"]))]
#[case::controller_create("POST", "/_plugins/_ml/controllers/a", cluster(&["cluster:admin/opensearch/ml/controllers/create"]))]
#[case::controller_get("GET", "/_plugins/_ml/controllers/a", cluster(&["cluster:admin/opensearch/ml/controllers/get"]))]
#[case::controller_update("PUT", "/_plugins/_ml/controllers/a", cluster(&["cluster:admin/opensearch/ml/controllers/update"]))]
#[case::controller_delete("DELETE", "/_plugins/_ml/controllers/a", cluster(&["cluster:admin/opensearch/ml/controllers/delete"]))]
#[case::model_stream("POST", "/_plugins/_ml/models/a/_predict/stream", cluster(&["cluster:admin/opensearch/ml/predict/stream"]))]
#[case::agent_stream("POST", "/_plugins/_ml/agents/a/_execute/stream", cluster(&["cluster:admin/opensearch/ml/execute/stream"]))]
#[case::model_predict("POST", "/_plugins/_ml/models/a/_predict", cluster(&["cluster:admin/opensearch/ml/predict"]))]
#[case::algorithm_predict("POST", "/_plugins/_ml/_predict/text_embedding/a", cluster(&["cluster:admin/opensearch/ml/predict"]))]
#[case::group_register("POST", "/_plugins/_ml/model_groups/_register", cluster(&["cluster:admin/opensearch/ml/register_model_group"]))]
#[case::group_search("GET", "/_plugins/_ml/model_groups/_search", cluster(&["cluster:admin/opensearch/ml/model_groups/search"]))]
#[case::group_get("GET", "/_plugins/_ml/model_groups/a", cluster(&["cluster:admin/opensearch/ml/model_groups/get"]))]
#[case::group_update("PUT", "/_plugins/_ml/model_groups/a", cluster(&["cluster:admin/opensearch/ml/update_model_group"]))]
#[case::group_delete("DELETE", "/_plugins/_ml/model_groups/a", cluster(&["cluster:admin/opensearch/ml/model_groups/delete"]))]
#[case::task_search("GET", "/_plugins/_ml/tasks/_search", cluster(&["cluster:admin/opensearch/ml/tasks/search"]))]
#[case::task_get("GET", "/_plugins/_ml/tasks/a", cluster(&["cluster:admin/opensearch/ml/tasks/get"]))]
#[case::task_delete("DELETE", "/_plugins/_ml/tasks/a", cluster(&["cluster:admin/opensearch/ml/tasks/delete"]))]
#[case::ml_unknown("GET", "/_plugins/_ml/nope", cluster(&[UNCLASSIFIED]))]
#[case::detector_write("POST", "/_plugins/_anomaly_detection/detectors", cluster(&["cluster:admin/opendistro/ad/detector/write"]))]
#[case::detector_replace("PUT", "/_plugins/_anomaly_detection/detectors/a", cluster(&["cluster:admin/opendistro/ad/detector/write"]))]
#[case::detector_get("GET", "/_plugins/_anomaly_detection/detectors/a", cluster(&["cluster:admin/opendistro/ad/detectors/get"]))]
#[case::detector_head("HEAD", "/_plugins/_anomaly_detection/detectors/a", cluster(&["cluster:admin/opendistro/ad/detectors/get"]))]
#[case::detector_delete("DELETE", "/_plugins/_anomaly_detection/detectors/a", cluster(&["cluster:admin/opendistro/ad/detector/delete"]))]
#[case::detector_count("GET", "/_plugins/_anomaly_detection/detectors/count", cluster(&["cluster:admin/opendistro/ad/detector/info"]))]
#[case::detector_match("GET", "/_plugins/_anomaly_detection/detectors/match", cluster(&["cluster:admin/opendistro/ad/detector/info"]))]
#[case::detector_search("GET", "/_plugins/_anomaly_detection/detectors/_search", cluster(&["cluster:admin/opendistro/ad/detector/search"]))]
#[case::detector_search_with_body("POST", "/_plugins/_anomaly_detection/detectors/_search", cluster(&["cluster:admin/opendistro/ad/detector/search"]))]
#[case::detector_validate("POST", "/_plugins/_anomaly_detection/detectors/_validate", cluster(&["cluster:admin/opendistro/ad/detector/validate"]))]
#[case::detector_validate_part("POST", "/_plugins/_anomaly_detection/detectors/_validate/model", cluster(&["cluster:admin/opendistro/ad/detector/validate"]))]
#[case::detector_preview("POST", "/_plugins/_anomaly_detection/detectors/_preview", cluster(&["cluster:admin/opendistro/ad/detector/preview"]))]
#[case::detector_preview_one("POST", "/_plugins/_anomaly_detection/detectors/a/_preview", cluster(&["cluster:admin/opendistro/ad/detector/preview"]))]
#[case::detector_tasks("POST", "/_plugins/_anomaly_detection/detectors/tasks/_search", cluster(&["cluster:admin/opendistro/ad/tasks/search"]))]
#[case::detector_results("GET", "/_plugins/_anomaly_detection/detectors/results/_search", cluster(&["cluster:admin/opendistro/ad/result/search"]))]
#[case::detector_results_of_an_index("POST", "/_plugins/_anomaly_detection/detectors/results/_search/i", cluster(&["cluster:admin/opendistro/ad/result/search"]))]
#[case::detector_results_delete("DELETE", "/_plugins/_anomaly_detection/detectors/results", cluster(&["cluster:admin/opendistro/ad/results/delete"]))]
#[case::detector_top("GET", "/_plugins/_anomaly_detection/detectors/a/results/_topAnomalies", cluster(&["cluster:admin/opendistro/ad/result/topAnomalies"]))]
#[case::detector_start("POST", "/_plugins/_anomaly_detection/detectors/a/_start", cluster(&["cluster:admin/opendistro/ad/detector/jobmanagement"]))]
#[case::detector_stop("POST", "/_plugins/_anomaly_detection/detectors/a/_stop", cluster(&["cluster:admin/opendistro/ad/detector/jobmanagement"]))]
#[case::detector_profile("GET", "/_plugins/_anomaly_detection/detectors/a/_profile", cluster(&["cluster:admin/opendistro/ad/detectors/get"]))]
#[case::detector_profile_part("GET", "/_plugins/_anomaly_detection/detectors/a/_profile/models", cluster(&["cluster:admin/opendistro/ad/detectors/get"]))]
#[case::detector_stats("GET", "/_plugins/_anomaly_detection/stats", cluster(&["cluster:admin/opendistro/ad/detector/stats"]))]
#[case::detector_stats_of_a_node("GET", "/_plugins/_anomaly_detection/n/stats", cluster(&["cluster:admin/opendistro/ad/detector/stats"]))]
#[case::detector_stats_part("GET", "/_plugins/_anomaly_detection/stats/x", cluster(&["cluster:admin/opendistro/ad/detector/stats"]))]
#[case::detector_stats_part_of_a_node("GET", "/_plugins/_anomaly_detection/n/stats/x", cluster(&["cluster:admin/opendistro/ad/detector/stats"]))]
#[case::detector_unknown("PATCH", "/_plugins/_anomaly_detection/detectors/a", cluster(&[UNCLASSIFIED]))]
#[case::detector_other("GET", "/_plugins/_anomaly_detection/x", cluster(&[UNCLASSIFIED]))]
#[case::transform_list("GET", "/_plugins/_transform", cluster(&["cluster:admin/opendistro/transform/get_transforms"]))]
#[case::transform_preview_at_root("POST", "/_plugins/_transform", cluster(&["cluster:admin/opendistro/transform/preview"]))]
#[case::transform_without_id("PUT", "/_plugins/_transform", cluster(&["cluster:admin/opendistro/transform/index"]))]
#[case::transform_preview("POST", "/_plugins/_transform/_preview", cluster(&["cluster:admin/opendistro/transform/preview"]))]
#[case::transform_get("GET", "/_plugins/_transform/a", cluster(&["cluster:admin/opendistro/transform/get"]))]
#[case::transform_head("HEAD", "/_plugins/_transform/a", cluster(&["cluster:admin/opendistro/transform/get"]))]
#[case::transform_write("PUT", "/_plugins/_transform/a", cluster(&["cluster:admin/opendistro/transform/index"]))]
#[case::transform_delete("DELETE", "/_plugins/_transform/a", cluster(&["cluster:admin/opendistro/transform/delete"]))]
#[case::transform_start("POST", "/_plugins/_transform/a/_start", cluster(&["cluster:admin/opendistro/transform/start"]))]
#[case::transform_stop("POST", "/_plugins/_transform/a/_stop", cluster(&["cluster:admin/opendistro/transform/stop"]))]
#[case::transform_explain("GET", "/_plugins/_transform/a/_explain", cluster(&["cluster:admin/opendistro/transform/explain"]))]
#[case::transform_unknown("GET", "/_plugins/_transform/a/b", cluster(&[UNCLASSIFIED]))]
#[case::alerting_unknown("GET", "/_plugins/_alerting/destinations", cluster(&[UNCLASSIFIED]))]
#[case::notifications_list("GET", "/_plugins/_notifications/configs", cluster(&["cluster:admin/opensearch/notifications/configs/get"]))]
#[case::notifications_get("GET", "/_plugins/_notifications/configs/a", cluster(&["cluster:admin/opensearch/notifications/configs/get"]))]
#[case::notifications_create("POST", "/_plugins/_notifications/configs", cluster(&["cluster:admin/opensearch/notifications/configs/create"]))]
#[case::notifications_update("PUT", "/_plugins/_notifications/configs/a", cluster(&["cluster:admin/opensearch/notifications/configs/update"]))]
#[case::notifications_delete("DELETE", "/_plugins/_notifications/configs/a", cluster(&["cluster:admin/opensearch/notifications/configs/delete"]))]
#[case::notifications_delete_many("DELETE", "/_plugins/_notifications/configs", cluster(&["cluster:admin/opensearch/notifications/configs/delete"]))]
#[case::notifications_features("GET", "/_plugins/_notifications/features", cluster(&["cluster:admin/opensearch/notifications/features"]))]
#[case::notifications_channels("GET", "/_plugins/_notifications/channels", cluster(&["cluster:admin/opensearch/notifications/channels/get"]))]
#[case::notifications_test("POST", "/_plugins/_notifications/feature/test/a", cluster(&["cluster:admin/opensearch/notifications/test_message"]))]
#[case::rollup_start("POST", "/_plugins/_rollup/jobs/r/_start", cluster(&["cluster:admin/opendistro/rollup/start"]))]
#[case::sql_close("POST", "/_plugins/_sql/close", cluster(&["cluster:admin/opensearch/ql/sql/query"]))]
#[case::scroll("POST", "/_search/scroll", cluster(&["indices:data/read/scroll"]))]
#[case::clear_scroll("DELETE", "/_search/scroll/_all", cluster(&["indices:data/read/scroll/clear"]))]
#[case::create_pit(
    "POST",
    "/logs/_search/point_in_time",
    index("indices:data/read/point_in_time/create", "logs", false)
)]
#[case::list_pits("GET", "/_search/point_in_time/_all", cluster(&["indices:data/read/point_in_time/readall"]))]
#[case::remote_info("GET", "/_remote/info", cluster(&["cluster:monitor/remote/info"]))]
#[case::list_tasks("GET", "/_tasks", cluster(&["cluster:monitor/tasks/lists"]))]
#[case::get_task("GET", "/_tasks/node:1", cluster(&["cluster:monitor/task/get"]))]
#[case::delete_task("DELETE", "/_tasks/node:1", cluster(&["cluster:admin/tasks/delete"]))]
#[case::rethrottle("POST", "/_reindex/node:1/_rethrottle", cluster(&["cluster:admin/reindex/rethrottle"]))]
#[case::cancel_task("POST", "/_tasks/node:1/_cancel", cluster(&["cluster:admin/tasks/cancel"]))]
#[case::cancel_tasks("POST", "/_tasks/_cancel", cluster(&["cluster:admin/tasks/cancel"]))]
#[case::get_pipelines("GET", "/_ingest/pipeline", cluster(&["cluster:admin/ingest/pipeline/get"]))]
#[case::analyze("POST", "/_analyze", index("indices:admin/analyze", "*", false))]
#[case::analyze_index("GET", "/logs/_analyze", index("indices:admin/analyze", "logs", false))]
#[case::validate(
    "GET",
    "/_validate/query",
    index("indices:admin/validate/query", "*", false)
)]
#[case::validate_index(
    "POST",
    "/logs/_validate/query",
    index("indices:admin/validate/query", "logs", false)
)]
#[case::explain(
    "GET",
    "/logs/_explain/1",
    index("indices:data/read/explain", "logs", false)
)]
#[case::term_vectors(
    "GET",
    "/logs/_termvectors/1",
    index("indices:data/read/tv", "logs", false)
)]
#[case::term_vectors_of_a_body(
    "POST",
    "/logs/_termvectors",
    index("indices:data/read/tv", "logs", false)
)]
#[case::several_term_vectors("GET", "/_mtermvectors", cluster(&["indices:data/read/mtv"]))]
#[case::several_term_vectors_of_an_index("POST", "/logs/_mtermvectors", cluster(&["indices:data/read/mtv"]))]
#[case::grok_patterns("GET", "/_ingest/processor/grok", cluster(&["cluster:admin/ingest/processor/grok/get"]))]
#[case::put_pipeline("PUT", "/_ingest/pipeline/logs", cluster(&["cluster:admin/ingest/pipeline/put"]))]
#[case::get_synonyms("GET", "/_synonyms", cluster(&["cluster:admin/synonyms/get"]))]
#[case::get_synonym_rule("GET", "/_synonyms/s/r", cluster(&["cluster:admin/synonyms/get"]))]
#[case::put_synonyms("PUT", "/_synonyms/s", cluster(&["cluster:admin/synonyms/put"]))]
#[case::delete_synonyms("DELETE", "/_synonyms/s", cluster(&["cluster:admin/synonyms/delete"]))]
#[case::delete_pipeline("DELETE", "/_ingest/pipeline/logs", cluster(&["cluster:admin/ingest/pipeline/delete"]))]
#[case::simulate("POST", "/_ingest/pipeline/logs/_simulate", cluster(&["cluster:admin/ingest/pipeline/simulate"]))]
#[case::simulate_inline("POST", "/_ingest/pipeline/_simulate", cluster(&["cluster:admin/ingest/pipeline/simulate"]))]
#[case::delete_pit("DELETE", "/_search/point_in_time", cluster(&["indices:data/read/point_in_time/delete"]))]
#[case::scale(
    "POST",
    "/logs/_scale",
    index("indices:admin/scale/search_only", "logs", false)
)]
#[case::close("POST", "/logs/_close", index("indices:admin/close", "logs", false))]
#[case::open("POST", "/logs/_open", index("indices:admin/open", "logs", false))]
#[case::block(
    "PUT",
    "/logs/_block/write",
    index("indices:admin/block/add", "logs", false)
)]
#[case::clone("POST", "/logs/_clone/copy", resize())]
#[case::split("PUT", "/logs/_split/copy", resize())]
#[case::shrink("POST", "/logs/_shrink/copy", resize())]
#[case::component_template("PUT", "/_component_template/c", cluster(&["cluster:admin/component_template/put"]))]
#[case::flush("POST", "/logs/_flush", index("indices:admin/flush", "logs", false))]
#[case::synced_flush(
    "POST",
    "/logs/_flush/synced",
    index("indices:admin/flush", "logs", false)
)]
#[case::synced_flush_all("GET", "/_flush/synced", index("indices:admin/flush", "*", false))]
#[case::one_setting(
    "GET",
    "/logs/_setting/a",
    index("indices:monitor/settings/get", "logs", false)
)]
#[case::open_nothing("POST", "/_open", cluster(&[]))]
#[case::close_nothing("POST", "/_close", cluster(&[]))]
#[case::forcemerge("POST", "/_forcemerge", index("indices:admin/forcemerge", "*", false))]
#[case::cache_clear(
    "POST",
    "/logs/_cache/clear",
    index("indices:admin/cache/clear", "logs", false)
)]
#[case::edgewit_docs("GET", "/_edgewit/docs", cluster(&["cluster:monitor/main"]))]
#[case::change_feed(
    "GET",
    "/_edgewit/logs/_changes",
    index("indices:data/read/changes", "logs", false)
)]
#[case::decoded_name(
    "GET",
    "/logs%2A/_search",
    index("indices:data/read/search", "logs*", false)
)]
fn endpoints_need_opensearchs_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] expected: Access,
) {
    assert_eq!(classify(method, path), expected);
}

#[rstest]
#[case::bulk("POST", "/_bulk", &["indices:data/write/bulk"], Body::Bulk { default_index: None })]
#[case::index_bulk("PUT", "/logs/_bulk", &["indices:data/write/bulk"], Body::Bulk { default_index: Some("logs".to_owned()) })]
#[case::mget("GET", "/logs/_mget", &["indices:data/read/mget"], Body::Mget { default_index: Some("logs".to_owned()) })]
#[case::msearch("POST", "/_msearch", &["indices:data/read/msearch"], Body::Msearch { default_index: None })]
#[case::reindex("POST", "/_reindex", &["indices:data/write/reindex"], Body::Reindex)]
#[case::aliases("POST", "/_aliases", &[], Body::Aliases)]
#[case::sql("POST", "/_plugins/_sql", &["cluster:admin/opensearch/ql/sql/query"], Body::Sql)]
#[case::ppl("POST", "/_plugins/_ppl", &["cluster:admin/opensearch/ppl"], Body::Ppl)]
#[case::explained_sql("POST", "/_plugins/_sql/_explain", &["cluster:admin/opensearch/ql/sql/query"], Body::Sql)]
#[case::explained_ppl("POST", "/_plugins/_ppl/_explain", &["cluster:admin/opensearch/ppl"], Body::Ppl)]
fn requests_that_name_indices_in_their_body_are_checked_item_by_item(
    #[case] method: &str,
    #[case] path: &str,
    #[case] cluster: &[&'static str],
    #[case] body: Body,
) {
    assert_eq!(
        classify(method, path),
        Access::Check(Required {
            cluster: cluster.to_vec(),
            body: Some(body),
            ..Required::default()
        })
    );
}

#[rstest]
#[case::plugins("/_plugins/_security/api/internalusers/kirk", &["api", "internalusers", "kirk"])]
#[case::legacy("/_opendistro/_security/authinfo", &["authinfo"])]
fn security_endpoints_go_to_the_security_layer(#[case] path: &str, #[case] rest: &[&str]) {
    assert_eq!(
        classify("GET", path),
        Access::SecurityApi(rest.iter().map(|&part| part.to_owned()).collect())
    );
}

#[rstest]
#[case::unknown_system("GET", "/_no_such_api")]
#[case::unknown_endpoint("GET", "/logs/_no_such_api")]
#[case::trailing_slash("GET", "/logs/_search/")]
#[case::unknown_cat("GET", "/_cat/nope")]
fn an_endpoint_missing_from_the_table_is_closed(#[case] method: &str, #[case] path: &str) {
    assert_eq!(classify(method, path), cluster(&[UNCLASSIFIED]));
}

#[rstest]
#[case::plain("logs", "logs")]
#[case::star("logs%2A", "logs*")]
#[case::comma("a%2Cb", "a,b")]
#[case::bad_escape("50%", "50%")]
#[case::bad_hex("%zz", "%zz")]
fn path_segments_are_percent_decoded(#[case] segment: &str, #[case] decoded: &str) {
    assert_eq!(percent_decode(segment), decoded);
}

/// As the `_bulk` they are written with.
#[rstest]
#[case::otlp("/_otlp/v1/metrics", "metrics-otel-v1")]
#[case::otlp_into("/logs/_otlp/v1/metrics", "logs")]
#[case::prometheus("/_prometheus/api/v1/write", "metrics-otel-v1")]
#[case::prometheus_into("/logs/_prometheus/api/v1/write", "logs")]
fn metrics_need_the_permissions_of_a_bulk(#[case] path: &str, #[case] target: &str) {
    assert_eq!(
        classify("POST", path),
        Access::Check(Required {
            cluster: vec!["indices:data/write/bulk"],
            indices: vec![("indices:data/write/bulk[s]", target.to_owned())],
            creates: true,
            ..Required::default()
        })
    );
}
