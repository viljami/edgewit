//! Models, agents and their memory.

use rstest::rstest;

use super::{super::cluster, *};

#[rstest]
#[case::train("POST", "/_plugins/_ml/_train/kmeans", cluster(&["cluster:admin/opensearch/ml/train"]))]
#[case::execute("POST", "/_plugins/_ml/_execute/anomaly_localization", cluster(&["cluster:admin/opensearch/ml/execute"]))]
#[case::train_predict("POST", "/_plugins/_ml/_train_predict/kmeans", cluster(&["cluster:admin/opensearch/ml/trainAndPredict"]))]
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
fn models_and_agents_need_opensearchs_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] expected: Access,
) {
    assert_eq!(classify(method, path), expected);
}
