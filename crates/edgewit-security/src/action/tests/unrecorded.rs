//! Permissions that a user without a role cannot get out of OpenSearch: it refuses the request for another reason first.
//! The names are those of its plugins.

use rstest::rstest;

use super::{Access, Required, classify, cluster, index};

#[rstest]
#[case::counts_of_observability("GET", "/_plugins/_observability/_local/stats", &[])]
#[case::train("POST", "/_plugins/_knn/models/_train", &["cluster:admin/knn_training_job_router_action", "cluster:admin/knn_training_job_route_decision_info_action", "cluster:admin/knn_training_model_action"])]
#[case::clear_vectors("GET", "/_plugins/_knn/clear_cache/logs", &["cluster:admin/clear_cache_action"])]
#[case::add_features("POST", "/_ltr/_featureset/f/_addfeatures/a", &["cluster:admin/ltr/store/add-features-to-set"])]
#[case::create_model("POST", "/_ltr/_featureset/f/_createmodel", &["cluster:admin/ltr/store/create-model-from-set"])]
#[case::feature_stores("GET", "/_ltr", &["cluster:admin/ltr/featurestore/list"])]
#[case::a_feature_set("GET", "/_ltr/s/_featureset/f", &["cluster:admin/ltr/featurestore/list"])]
#[case::put_a_feature_set("PUT", "/_ltr/_featureset/f", &["cluster:admin/ltr/featurestore/data"])]
#[case::delete_a_feature_store("DELETE", "/_ltr/s", &["cluster:admin/ltr/featurestore/data"])]
#[case::validate_an_experiment("GET", "/_plugins/_search_relevance/experiments/e/validate", &["cluster:admin/opensearch/search_relevance/experiment/validate"])]
fn an_endpoint_of_a_plugin_needs_its_actions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] actions: &[&'static str],
) {
    assert_eq!(classify(method, path), cluster(actions));
}

/// The permission is on the index that is made, and on the streams that are named.
#[rstest]
#[case::feature_store("PUT", "/_ltr", "indices:admin/create", ".ltrstore")]
#[case::named_feature_store("PUT", "/_ltr/s", "indices:admin/create", ".ltrstore_s")]
#[case::create_stream(
    "PUT",
    "/_data_stream/logs",
    "indices:admin/data_stream/create",
    "logs"
)]
#[case::delete_stream(
    "DELETE",
    "/_data_stream/logs",
    "indices:admin/data_stream/delete",
    "logs"
)]
#[case::stream("GET", "/_data_stream/logs", "indices:admin/data_stream/get", "logs")]
#[case::streams("GET", "/_data_stream", "indices:admin/data_stream/get", "*")]
#[case::numbers_of_a_stream(
    "GET",
    "/_data_stream/logs/_stats",
    "indices:monitor/data_stream/stats",
    "logs"
)]
#[case::numbers_of_streams(
    "GET",
    "/_data_stream/_stats",
    "indices:monitor/data_stream/stats",
    "*"
)]
fn an_endpoint_needs_its_action_on_what_it_names(
    #[case] method: &str,
    #[case] path: &str,
    #[case] action: &'static str,
    #[case] expression: &str,
) {
    assert_eq!(classify(method, path), index(action, expression, false));
}

/// A restore writes indices, which its user must be allowed to.
#[test]
fn a_restore_needs_to_create_and_write_indices() {
    let every = |action| (action, "*".to_owned());
    assert_eq!(
        classify("POST", "/_snapshot/repo/snap/_restore"),
        Access::Check(Required {
            cluster: vec!["cluster:admin/snapshot/restore"],
            indices: vec![
                every("indices:admin/create"),
                every("indices:data/write/index")
            ],
            ..Required::default()
        })
    );
}
