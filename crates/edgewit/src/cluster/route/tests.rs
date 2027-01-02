use axum::http::Method;
use rstest::rstest;
use serde_json::json;

use super::{Kind, classify, fill, percent_decode, rewritten, sum_into};

fn document(index: &str, id: &str) -> Kind {
    Kind::Document {
        index: index.to_owned(),
        id: id.to_owned(),
    }
}

#[rstest]
#[case::create_index(Method::PUT, "/logs", Kind::Metadata)]
#[case::make_a_connector(Method::POST, "/_plugins/_ml/connectors/_create", Kind::Metadata)]
#[case::deploy_a_model(Method::POST, "/_plugins/_ml/models/m/_deploy", Kind::Metadata)]
#[case::make_a_data_source(Method::POST, "/_plugins/_query/_datasources", Kind::Metadata)]
#[case::ask_a_data_source(Method::POST, "/_plugins/_directquery/_query/p", Kind::Local)]
#[case::settings_of_sql(Method::PUT, "/_plugins/_query/settings", Kind::Metadata)]
#[case::explain_sql(Method::POST, "/_plugins/_sql/_explain", Kind::Local)]
#[case::save_a_notebook(Method::POST, "/_plugins/_observability/object", Kind::Local)]
#[case::show_the_icon(Method::GET, "/favicon.ico", Kind::Local)]
#[case::show_a_model(Method::GET, "/_plugins/_ml/models/m", Kind::Local)]
#[case::count_models(Method::GET, "/_plugins/_ml/stats/ml_request_count", Kind::NodesStats)]
#[case::count_models_of_nodes(Method::GET, "/_plugins/_ml/n1/stats", Kind::NodesStats)]
#[case::watch_models(Method::GET, "/_plugins/_ml/profile/models/m", Kind::NodesStats)]
#[case::a_model_called_stats(Method::GET, "/_plugins/_ml/models/stats", Kind::Local)]
#[case::load_a_model(Method::POST, "/_plugins/_ml/models/m/_load", Kind::Metadata)]
#[case::begin_a_session(
    Method::POST,
    "/_plugins/_ml/memory_containers/c/memories/sessions",
    Kind::Local
)]
#[case::train_a_model(Method::POST, "/_plugins/_ml/_train/kmeans", Kind::Manager)]
#[case::run_an_algorithm(
    Method::POST,
    "/_plugins/_ml/_execute/anomaly_localization",
    Kind::Local
)]
#[case::learn_from_rows(Method::POST, "/_plugins/_ml/_train_predict/kmeans", Kind::Local)]
#[case::call_a_model(Method::POST, "/_plugins/_ml/models/m/_predict", Kind::Local)]
#[case::hear_a_model(Method::POST, "/_plugins/_ml/models/m/_predict/stream", Kind::Local)]
#[case::hear_an_agent(Method::POST, "/_plugins/_ml/agents/a/_execute/stream", Kind::Local)]
#[case::set_things_up(
    Method::POST,
    "/_plugins/_flow_framework/workflow/w/_provision",
    Kind::Manager
)]
#[case::what_was_set_up(
    Method::GET,
    "/_plugins/_flow_framework/workflow/w/_status",
    Kind::Manager
)]
#[case::limit_a_model(Method::POST, "/_plugins/_ml/controllers/m", Kind::Metadata)]
#[case::show_limits(Method::GET, "/_plugins/_ml/controllers/m", Kind::Local)]
#[case::a_model_called_stats_has_limits(
    Method::GET,
    "/_plugins/_ml/controllers/stats",
    Kind::Local
)]
#[case::announce_a_model(Method::POST, "/_plugins/_ml/models/_register_meta", Kind::Metadata)]
#[case::send_a_chunk(
    Method::POST,
    "/_plugins/_ml/models/m/upload_chunk/0",
    Kind::RemoteMetadata
)]
#[case::send_a_chunk_by_its_old_name(
    Method::POST,
    "/_plugins/_ml/models/m/chunk/0",
    Kind::RemoteMetadata
)]
#[case::call_for_embeddings(Method::POST, "/_plugins/_ml/_predict/text_embedding/m", Kind::Local)]
#[case::search_models(Method::POST, "/_plugins/_ml/models/_search", Kind::Local)]
#[case::begin_a_conversation(Method::POST, "/_plugins/_ml/memory", Kind::Local)]
#[case::change_a_message(Method::PUT, "/_plugins/_ml/memory/message/m", Kind::Local)]
#[case::explain(Method::GET, "/logs/_explain/1", document("logs", "1"))]
#[case::term_vectors(Method::POST, "/logs/_termvectors/1", document("logs", "1"))]
#[case::term_vectors_of_a_body(Method::POST, "/logs/_termvectors", Kind::Local)]
#[case::several_term_vectors(Method::GET, "/logs/_mtermvectors", Kind::Local)]
#[case::validate(Method::GET, "/logs/_validate/query", Kind::Local)]
#[case::scroll(Method::POST, "/_search/scroll", Kind::Held)]
#[case::free_scrolls(Method::DELETE, "/_search/scroll/_all", Kind::Held)]
#[case::list_pits(Method::GET, "/_search/point_in_time/_all", Kind::Held)]
#[case::create_pit(Method::POST, "/logs/_search/point_in_time", Kind::Local)]
#[case::make_a_workload_group(Method::PUT, "/_wlm/workload_group", Kind::Metadata)]
#[case::remove_a_workload_group(Method::DELETE, "/_wlm/workload_group/g", Kind::Metadata)]
#[case::show_workload_groups(Method::GET, "/_wlm/workload_group", Kind::Local)]
#[case::make_a_rule(Method::PUT, "/_rules/workload_group", Kind::Metadata)]
#[case::remove_a_rule(Method::DELETE, "/_rules/workload_group/r", Kind::Metadata)]
#[case::show_rules(Method::GET, "/_rules/workload_group", Kind::Local)]
#[case::workload_stats(Method::GET, "/_wlm/stats", Kind::Local)]
#[case::delete_index(Method::DELETE, "/logs", Kind::Metadata)]
#[case::put_mapping(Method::PUT, "/logs/_mapping", Kind::Metadata)]
#[case::put_settings(Method::PUT, "/logs/_settings", Kind::Metadata)]
#[case::to_the_warm_nodes(Method::POST, "/logs/_tier/warm", Kind::Metadata)]
#[case::to_the_hot_nodes(Method::POST, "/logs/_tier/hot", Kind::Metadata)]
#[case::cancel_a_move(Method::POST, "/_tier/_cancel/logs", Kind::Metadata)]
#[case::moving(Method::GET, "/logs/_tier", Kind::Local)]
#[case::all_moving(Method::GET, "/_tier/all", Kind::Local)]
#[case::pause_a_stream(Method::POST, "/logs/ingestion/_pause", Kind::Metadata)]
#[case::resume_a_stream(Method::POST, "/logs/ingestion/_resume", Kind::Metadata)]
#[case::state_of_a_stream(Method::GET, "/logs/ingestion/_state", Kind::Local)]
#[case::put_alias(Method::PUT, "/logs/_alias/all", Kind::Metadata)]
#[case::aliases(Method::POST, "/_aliases", Kind::Metadata)]
#[case::alias_in_the_body(Method::PUT, "/_alias", Kind::Metadata)]
#[case::named_alias(Method::POST, "/_aliases/all", Kind::Metadata)]
#[case::read_aliases(Method::GET, "/_alias/all", Kind::Local)]
#[case::upgrade(Method::POST, "/_upgrade", Kind::Broadcast)]
#[case::upgrade_of_an_index(Method::POST, "/logs/_upgrade", Kind::Broadcast)]
#[case::upgrade_status(Method::GET, "/logs/_upgrade", Kind::Local)]
#[case::stream(Method::POST, "/_bulk/stream", Kind::Local)]
#[case::stream_to_an_index(Method::PUT, "/logs/_bulk/stream", Kind::Local)]
#[case::a_template_called_simulate(Method::PUT, "/_index_template/_simulate", Kind::Metadata)]
#[case::pit_segments(Method::GET, "/_cat/pit_segments", Kind::Local)]
#[case::prune_blocks(Method::POST, "/_blockcache/prune", Kind::NodesStats)]
#[case::synced_flush(Method::POST, "/_flush/synced", Kind::Broadcast)]
#[case::synced_flush_of_an_index(Method::GET, "/logs/_flush/synced", Kind::Broadcast)]
#[case::explain_kept(Method::POST, "/_plugins/_ism/explain/logs", Kind::Local)]
#[case::add_a_policy(Method::POST, "/_plugins/_ism/add/logs", Kind::Metadata)]
#[case::template(Method::PUT, "/_index_template/t", Kind::Metadata)]
#[case::legacy_template(Method::DELETE, "/_template/t", Kind::Metadata)]
#[case::get_legacy_template(Method::GET, "/_template/t", Kind::Local)]
#[case::script(Method::PUT, "/_scripts/s", Kind::Metadata)]
#[case::script_for_searches(Method::POST, "/_scripts/s/template", Kind::Metadata)]
#[case::try_script(Method::POST, "/_scripts/painless/_execute", Kind::Local)]
#[case::script_classes(Method::GET, "/_scripts/painless/_context", Kind::Local)]
#[case::get_script(Method::GET, "/_scripts/s", Kind::Local)]
#[case::search_pipeline(Method::PUT, "/_search/pipeline/p", Kind::Metadata)]
#[case::delete_search_pipeline(Method::DELETE, "/_search/pipeline/p", Kind::Metadata)]
#[case::get_search_pipeline(Method::GET, "/_search/pipeline/p", Kind::Local)]
#[case::search_template(Method::POST, "/logs/_search/template", Kind::Local)]
#[case::cluster_settings(Method::PUT, "/_cluster/settings", Kind::Metadata)]
#[case::insights_settings(Method::PUT, "/_insights/settings", Kind::Metadata)]
#[case::get_insights_settings(Method::GET, "/_insights/settings", Kind::Local)]
#[case::rollover(Method::POST, "/logs/_rollover", Kind::Metadata)]
#[case::get_index(Method::GET, "/logs", Kind::Local)]
#[case::get_mapping(Method::GET, "/logs/_mapping", Kind::Local)]
#[case::get_template(Method::GET, "/_index_template/t", Kind::Local)]
#[case::simulated_index(Method::POST, "/_index_template/_simulate_index/a", Kind::Local)]
#[case::simulated_template(Method::POST, "/_index_template/_simulate", Kind::Local)]
#[case::health(Method::GET, "/_cluster/health", Kind::Local)]
#[case::put_doc(Method::PUT, "/logs/_doc/1", document("logs", "1"))]
#[case::get_doc(Method::GET, "/logs/_doc/a%2Fb", document("logs", "a%2Fb"))]
#[case::create_doc(Method::PUT, "/logs/_create/1", document("logs", "1"))]
#[case::update_doc(Method::POST, "/logs/_update/1", document("logs", "1"))]
#[case::auto_id(Method::POST, "/logs/_doc", Kind::AutoId { index: "logs".to_owned() })]
#[case::bulk(Method::POST, "/_bulk", Kind::Bulk)]
#[case::index_bulk(Method::POST, "/logs/_bulk", Kind::Bulk)]
#[case::search(Method::POST, "/logs/_search", Kind::Search)]
#[case::count(Method::GET, "/_count", Kind::Search)]
#[case::msearch(Method::POST, "/_msearch", Kind::Search)]
#[case::refresh(Method::POST, "/logs/_refresh", Kind::Broadcast)]
#[case::refresh_all(Method::POST, "/_refresh", Kind::Broadcast)]
#[case::delete_by_query(Method::POST, "/logs/_delete_by_query", Kind::Broadcast)]
#[case::update_by_query(Method::POST, "/logs/_update_by_query", Kind::Broadcast)]
#[case::reindex(Method::POST, "/_reindex", Kind::Reindex)]
#[case::rethrottle(Method::POST, "/_reindex/n:1/_rethrottle", Kind::Tasks)]
#[case::delete_task(Method::DELETE, "/_tasks/n:1", Kind::Tasks)]
#[case::put_repository(Method::PUT, "/_snapshot/backups", Kind::Metadata)]
#[case::delete_repository(Method::DELETE, "/_snapshot/backups", Kind::Metadata)]
#[case::get_repository(Method::GET, "/_snapshot/backups", Kind::Local)]
#[case::create_snapshot(Method::PUT, "/_snapshot/backups/s1", Kind::Snapshot)]
#[case::delete_snapshot(Method::DELETE, "/_snapshot/backups/s1", Kind::Local)]
#[case::restore(Method::POST, "/_snapshot/backups/s1/_restore", Kind::Local)]
#[case::cleanup(Method::POST, "/_snapshot/backups/_cleanup", Kind::Local)]
#[case::clone(Method::PUT, "/_snapshot/backups/s1/_clone/s2", Kind::Local)]
#[case::verify(Method::POST, "/_snapshot/backups/_verify", Kind::Verify)]
#[case::status(Method::GET, "/_snapshot/backups/s1/_status", Kind::Local)]
#[case::stats(Method::GET, "/_stats", Kind::Broadcast)]
#[case::stats_metric(Method::GET, "/_stats/docs", Kind::Broadcast)]
#[case::index_stats(Method::GET, "/logs/_stats", Kind::Broadcast)]
#[case::index_stats_metric(Method::GET, "/logs/_stats/docs,store", Kind::Broadcast)]
#[case::nodes_stats(Method::GET, "/_nodes/stats", Kind::NodesStats)]
#[case::node_stats(Method::GET, "/_nodes/n1/stats/os", Kind::NodesStats)]
#[case::nodes_info(Method::GET, "/_nodes", Kind::Local)]
#[case::mget(Method::POST, "/_mget", Kind::Mget)]
#[case::index_mget(Method::GET, "/logs/_mget", Kind::Mget)]
#[case::knn_stats(Method::GET, "/_plugins/_knn/stats", Kind::NodesStats)]
#[case::knn_stats_of_nodes(Method::GET, "/_plugins/_knn/n1/stats/hit_count", Kind::NodesStats)]
#[case::prune(Method::POST, "/_filecache/prune", Kind::NodesStats)]
#[case::modify_streams(Method::POST, "/_data_stream/_modify", Kind::Metadata)]
#[case::exclude_by_name(Method::POST, "/_cluster/voting_config_exclusions/n1", Kind::Metadata)]
#[case::neural_stats(Method::GET, "/_plugins/_neural/stats", Kind::NodesStats)]
#[case::neural_stats_of_nodes(Method::GET, "/_plugins/_neural/n1/stats/x", Kind::NodesStats)]
#[case::ltr_stats(Method::GET, "/_plugins/_ltr/stats", Kind::NodesStats)]
#[case::ltr_stats_of_nodes(Method::GET, "/_plugins/_ltr/n1/stats/cache", Kind::NodesStats)]
#[case::knn_warmup(Method::GET, "/_plugins/_knn/warmup/logs", Kind::Broadcast)]
#[case::vector_models(Method::POST, "/_plugins/_knn/models/_search", Kind::Local)]
#[case::vector_model(Method::GET, "/_plugins/_knn/models/m", Kind::Local)]
#[case::train_a_vector_model(Method::POST, "/_plugins/_knn/models/_train", Kind::Manager)]
#[case::train_a_named_vector_model(Method::POST, "/_plugins/_knn/models/m/_train", Kind::Manager)]
#[case::remove_a_vector_model(Method::DELETE, "/_plugins/_knn/models/m", Kind::Manager)]
#[case::uploaded_maps(Method::GET, "/_plugins/geospatial/_upload/stats", Kind::NodesStats)]
#[case::upload_a_map(Method::PUT, "/_plugins/geospatial/geojson/_upload", Kind::Local)]
#[case::datasources(Method::GET, "/_plugins/geospatial/ip2geo/datasource", Kind::Local)]
#[case::new_datasource(Method::PUT, "/_plugins/geospatial/ip2geo/datasource/d", Kind::Manager)]
#[case::change_a_datasource(
    Method::PUT,
    "/_plugins/geospatial/ip2geo/datasource/d/_settings",
    Kind::Manager
)]
#[case::knn_clear_cache(Method::POST, "/_plugins/_knn/clear_cache/logs", Kind::Broadcast)]
#[case::async_search(Method::POST, "/_plugins/_asynchronous_search", Kind::Search)]
#[case::async_search_of(Method::POST, "/logs/_plugins/_asynchronous_search", Kind::Search)]
#[case::async_search_by_id(
    Method::GET,
    "/_plugins/_asynchronous_search/x",
    Kind::AsyncSearch { id: "x".to_owned() }
)]
#[case::transform_put(Method::PUT, "/_plugins/_transform/t", Kind::Metadata)]
#[case::transform_stop(Method::POST, "/_plugins/_transform/t/_stop", Kind::Metadata)]
#[case::transform_explain(Method::GET, "/_plugins/_transform/t/_explain", Kind::Local)]
#[case::transform_list(Method::GET, "/_plugins/_transform", Kind::Local)]
#[case::transform_preview(Method::POST, "/_plugins/_transform/_preview", Kind::Search)]
#[case::transform_preview_at_root(Method::POST, "/_plugins/_transform", Kind::Search)]
#[case::detector_create(
    Method::POST,
    "/_plugins/_anomaly_detection/detectors",
    Kind::RemoteMetadata
)]
#[case::detector_replace(
    Method::PUT,
    "/_plugins/_anomaly_detection/detectors/d",
    Kind::RemoteMetadata
)]
#[case::detector_start(
    Method::POST,
    "/_plugins/_anomaly_detection/detectors/d/_start",
    Kind::RemoteMetadata
)]
#[case::detector_get(Method::GET, "/_plugins/_anomaly_detection/detectors/d", Kind::Local)]
#[case::detector_search(
    Method::POST,
    "/_plugins/_anomaly_detection/detectors/_search",
    Kind::Local
)]
#[case::detector_validate(
    Method::POST,
    "/_plugins/_anomaly_detection/detectors/_validate/model",
    Kind::Local
)]
#[case::detector_preview(
    Method::POST,
    "/_plugins/_anomaly_detection/detectors/d/_preview",
    Kind::Local
)]
#[case::detector_top(
    Method::POST,
    "/_plugins/_anomaly_detection/detectors/d/results/_topAnomalies",
    Kind::Local
)]
#[case::detector_results_delete(
    Method::DELETE,
    "/_plugins/_anomaly_detection/detectors/results",
    Kind::Local
)]
#[case::detector_profile(
    Method::GET,
    "/_plugins/_anomaly_detection/detectors/d/_profile",
    Kind::Manager
)]
#[case::certificates(Method::GET, "/_plugins/_security/api/certificates", Kind::NodesStats)]
#[case::certificates_of(
    Method::GET,
    "/_plugins/_security/api/certificates/n1",
    Kind::NodesStats
)]
#[case::detector_stats(Method::GET, "/_plugins/_anomaly_detection/stats", Kind::Manager)]
#[case::detector_stats_of_a_node(
    Method::GET,
    "/_plugins/_anomaly_detection/n/stats",
    Kind::Manager
)]
#[case::detector_suggest(
    Method::POST,
    "/_plugins/_anomaly_detection/detectors/_suggest/history",
    Kind::Local
)]
#[case::forecaster_create(Method::POST, "/_plugins/_forecast/forecasters", Kind::RemoteMetadata)]
#[case::forecaster_run_once(
    Method::POST,
    "/_plugins/_forecast/forecasters/f/_run_once",
    Kind::RemoteMetadata
)]
#[case::forecaster_get(Method::GET, "/_plugins/_forecast/forecasters/f", Kind::Local)]
#[case::forecaster_search(Method::POST, "/_plugins/_forecast/forecasters/_search", Kind::Local)]
#[case::forecaster_tasks(
    Method::POST,
    "/_plugins/_forecast/forecasters/tasks/_search",
    Kind::Local
)]
#[case::forecaster_validate(Method::POST, "/_plugins/_forecast/forecasters/_validate", Kind::Local)]
#[case::forecaster_suggest(
    Method::POST,
    "/_plugins/_forecast/forecasters/_suggest/horizon",
    Kind::Local
)]
#[case::forecaster_top(
    Method::POST,
    "/_plugins/_forecast/forecasters/f/results/_topForecasts",
    Kind::Local
)]
#[case::forecaster_profile(
    Method::POST,
    "/_plugins/_forecast/forecasters/f/_profile/models",
    Kind::Manager
)]
#[case::forecaster_stats(Method::GET, "/_plugins/_forecast/stats/model_count", Kind::Manager)]
#[case::monitor_search(Method::POST, "/_plugins/_alerting/monitors/_search", Kind::Local)]
#[case::monitor_put(Method::PUT, "/_plugins/_alerting/monitors/m", Kind::RemoteMetadata)]
#[case::monitor_get(Method::GET, "/_plugins/_alerting/monitors/m", Kind::Local)]
#[case::monitor_run(Method::POST, "/_plugins/_alerting/monitors/m/_execute", Kind::Manager)]
#[case::monitor_try(Method::POST, "/_plugins/_alerting/monitors/_execute", Kind::Manager)]
#[case::monitor_indexes(Method::GET, "/_plugins/_alerting/remote/indexes", Kind::Local)]
#[case::monitor_stats(Method::GET, "/_plugins/_alerting/stats", Kind::Manager)]
#[case::monitor_acknowledge(
    Method::POST,
    "/_plugins/_alerting/monitors/m/_acknowledge/alerts",
    Kind::Manager
)]
#[case::analytics_search(
    Method::POST,
    "/_plugins/_security_analytics/rules/_search",
    Kind::Local
)]
#[case::correlation_rule_search(
    Method::POST,
    "/_plugins/_security_analytics/correlation/rules/_search",
    Kind::Local
)]
#[case::correlation_rule_new(
    Method::POST,
    "/_plugins/_security_analytics/correlation/rules",
    Kind::RemoteMetadata
)]
#[case::analytics_new(
    Method::POST,
    "/_plugins/_security_analytics/detectors",
    Kind::RemoteMetadata
)]
#[case::analytics_delete(
    Method::DELETE,
    "/_plugins/_security_analytics/rules/r",
    Kind::RemoteMetadata
)]
#[case::analytics_get(Method::GET, "/_plugins/_security_analytics/alerts", Kind::Local)]
#[case::analytics_acknowledge(
    Method::POST,
    "/_plugins/_security_analytics/detectors/d/_acknowledge/alerts",
    Kind::Manager
)]
#[case::workflow_new(Method::POST, "/_plugins/_alerting/workflows", Kind::RemoteMetadata)]
#[case::workflow_put(Method::PUT, "/_plugins/_alerting/workflows/w", Kind::RemoteMetadata)]
#[case::workflow_delete(
    Method::DELETE,
    "/_plugins/_alerting/workflows/w",
    Kind::RemoteMetadata
)]
#[case::workflow_get(Method::GET, "/_plugins/_alerting/workflows/w", Kind::Local)]
#[case::workflow_alerts(Method::GET, "/_plugins/_alerting/workflows/alerts", Kind::Local)]
#[case::workflow_run(
    Method::POST,
    "/_plugins/_alerting/workflows/w/_execute",
    Kind::Manager
)]
#[case::workflow_acknowledge(
    Method::POST,
    "/_plugins/_alerting/workflows/w/_acknowledge/alerts",
    Kind::Manager
)]
#[case::comment(Method::POST, "/_plugins/_alerting/comments/a", Kind::Local)]
#[case::async_search_stats(Method::GET, "/_plugins/_asynchronous_search/stats", Kind::NodesStats)]
#[case::async_search_stats_of(
    Method::GET,
    "/_plugins/_asynchronous_search/_nodes/n1/stats",
    Kind::NodesStats
)]
#[case::ism_policy(Method::PUT, "/_plugins/_ism/policies/p", Kind::Metadata)]
#[case::ism_change(Method::POST, "/_plugins/_ism/change_policy/logs", Kind::Metadata)]
#[case::ism_explain(Method::GET, "/_plugins/_ism/explain/logs", Kind::Local)]
#[case::rollup_job(Method::PUT, "/_plugins/_rollup/jobs/j", Kind::Metadata)]
#[case::rollup_start(Method::POST, "/_plugins/_rollup/jobs/j/_start", Kind::Metadata)]
#[case::rollup_explain(Method::GET, "/_plugins/_rollup/jobs/j/_explain", Kind::Local)]
#[case::sm_create(Method::POST, "/_plugins/_sm/policies/p", Kind::Metadata)]
#[case::sm_stop(Method::POST, "/_plugins/_sm/policies/p/_stop", Kind::Metadata)]
#[case::replication_start(
    Method::PUT,
    "/_plugins/_replication/copy/_start",
    Kind::RemoteMetadata
)]
#[case::replication_update(
    Method::PUT,
    "/_plugins/_replication/copy/_update",
    Kind::RemoteMetadata
)]
#[case::autofollow_add(Method::POST, "/_plugins/_replication/_autofollow", Kind::Metadata)]
#[case::autofollow_stats(Method::GET, "/_plugins/_replication/autofollow_stats", Kind::Manager)]
#[case::follower_stats(Method::GET, "/_plugins/_replication/follower_stats", Kind::Manager)]
#[case::leader_stats(Method::GET, "/_plugins/_replication/leader_stats", Kind::Local)]
#[case::replication_status(Method::GET, "/_plugins/_replication/copy/_status", Kind::Local)]
#[case::sm_explain(Method::GET, "/_plugins/_sm/policies/p/_explain", Kind::Local)]
#[case::exclude(Method::POST, "/_cluster/voting_config_exclusions", Kind::Metadata)]
#[case::drain_nodes(Method::POST, "/_cluster/deployment/a/drain", Kind::Metadata)]
#[case::deployments(Method::GET, "/_cluster/deployment", Kind::Local)]
#[case::take_a_zone_out(Method::PUT, "/_cluster/decommission/awareness/zone/a", Kind::Metadata)]
#[case::bring_a_zone_back(Method::DELETE, "/_cluster/decommission/awareness", Kind::Metadata)]
#[case::read_how_far_it_is(
    Method::GET,
    "/_cluster/decommission/awareness/zone/_status",
    Kind::Local
)]
#[case::weigh(
    Method::PUT,
    "/_cluster/routing/awareness/zone/weights",
    Kind::Metadata
)]
#[case::clear_weights(Method::DELETE, "/_cluster/routing/awareness/weights", Kind::Metadata)]
#[case::read_weights(Method::GET, "/_cluster/routing/awareness/zone/weights", Kind::Local)]
#[case::clear_exclusions(Method::DELETE, "/_cluster/voting_config_exclusions", Kind::Metadata)]
fn requests_are_routed_by_what_they_touch(
    #[case] method: Method,
    #[case] path: &str,
    #[case] expected: Kind,
) {
    assert_eq!(classify(&method, path), expected);
}

#[rstest]
#[case::plain("abc", "abc")]
#[case::slash("a%2Fb", "a/b")]
#[case::utf8("%C3%A4", "ä")]
#[case::invalid_escape("100%", "100%")]
#[case::bad_hex("%zz", "%zz")]
fn percent_escapes_are_decoded(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(percent_decode(text), expected);
}

#[test]
fn only_what_is_missing_is_filled_in() {
    let mut into = json!({"count": 2, "nodes": {"a": {"x": [1]}}});
    fill(
        &mut into,
        json!({"count": 3, "more": true, "nodes": {"a": {"x": [2], "y": 1}, "b": {}}}),
    );
    assert_eq!(
        into,
        json!({"count": 2, "more": true, "nodes": {"a": {"x": [1], "y": 1}, "b": {}}})
    );
}

#[test]
fn delete_by_query_answers_add_up() {
    let mut into = json!({
        "took": 5, "timed_out": false, "deleted": 2, "total": 3, "failures": [1],
        "batches": 1, "version_conflicts": 0
    });

    sum_into(
        &mut into,
        json!({
            "took": 9, "timed_out": true, "deleted": 4, "total": 4, "failures": [2],
            "batches": 1, "version_conflicts": 1
        }),
    );

    assert_eq!(
        into,
        json!({
            "took": 9, "timed_out": true, "deleted": 6, "total": 7, "failures": [1, 2],
            "batches": 2, "version_conflicts": 1
        })
    );
}

#[rstest]
#[case::nothing("/a/_doc/1", &[], &[], "/b/_doc/2")]
#[case::kept("/a/_doc/1?refresh&x=a%26b", &["routing"], &[], "/b/_doc/2?refresh&x=a%26b")]
#[case::dropped("/a?routing=r&refresh=true&%72outing=s", &["routing"], &[], "/b/_doc/2?refresh=true")]
#[case::replaced("/a?routing=r", &["routing"], &[("routing", "a&b c")], "/b/_doc/2?routing=a%26b%20c")]
#[case::alike("/a?my_routing=r", &["routing"], &[], "/b/_doc/2?my_routing=r")]
fn a_path_and_parameters_are_replaced(
    #[case] uri: &str,
    #[case] drops: &[&str],
    #[case] adds: &[(&str, &str)],
    #[case] expected: &str,
) {
    let uri = uri.parse().expect("a uri");
    let rewritten = rewritten(&uri, "/b/_doc/2", drops, adds).expect("a uri");
    assert_eq!(rewritten.to_string(), expected);
}
