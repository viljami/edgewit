use serde_json::json;

use super::{exposition::Exposition, families};

#[test]
fn a_family_has_help_type_and_escaped_labels() {
    let mut out = Exposition::new("p_");
    out.gauge("up", "Is it up", &[("a", "x\"y\\z\nw")], 1.0);
    out.gauge("up", "Is it up", &[("a", "b")], 0.25);
    out.gauge("inf", "Infinite", &[], f64::INFINITY);

    assert_eq!(
        out.render(),
        "# HELP p_up Is it up\n# TYPE p_up gauge\np_up{a=\"x\\\"y\\\\z\\nw\"} 1.0\np_up{a=\"b\"} 0.25\n\
         # HELP p_inf Infinite\n# TYPE p_inf gauge\np_inf{} +Inf\n"
    );
}

fn scrape_text() -> String {
    let health = json!({
        "status": "yellow", "timed_out": false, "number_of_nodes": 1, "number_of_data_nodes": 1,
        "active_primary_shards": 1, "active_shards": 1, "relocating_shards": 0, "initializing_shards": 0,
        "unassigned_shards": 1, "delayed_unassigned_shards": 0, "number_of_pending_tasks": 0,
        "number_of_in_flight_fetch": 0, "task_max_waiting_in_queue_millis": 1500,
        "active_shards_percent_as_number": 50.0,
        "indices": {"logs": {
            "status": "yellow", "number_of_shards": 1, "number_of_replicas": 1, "active_primary_shards": 1,
            "active_shards": 1, "relocating_shards": 0, "initializing_shards": 0, "unassigned_shards": 1
        }}
    });
    let node = json!({
        "name": "n1", "roles": ["cluster_manager", "data"],
        "indices": {"docs": {"count": 3, "deleted": 0}, "indexing": {"is_throttled": false, "index_time_in_millis": 250}},
        "os": {"cpu": {"percent": 7, "load_average": {"1m": 0.5}}},
        "fs": {"data": [{"path": "/data", "total_in_bytes": 100}]}
    });
    let indices = json!({"indices": {"logs": {
        "primaries": {"docs": {"count": 3}}, "total": {"docs": {"count": 3}}
    }}});
    families::render(
        "opensearch_",
        &families::Scrape {
            cluster: "c",
            cluster_uuid: "u",
            node_id: "id1",
            health: &health,
            node: &node,
            indices: &indices,
            version: &[("version", "3.10.1")],
        },
    )
}

#[test]
fn a_scrape_names_and_labels_gauges_as_the_plugin_does() {
    let text = scrape_text();
    let node = r#"cluster="c",cluster_uuid="u",node="n1",nodeid="id1""#;
    for line in [
        r#"opensearch_cluster_status{cluster="c",cluster_uuid="u"} 1.0"#.to_owned(),
        r#"opensearch_cluster_shards_number{cluster="c",cluster_uuid="u",type="unassigned"} 1.0"#.to_owned(),
        r#"opensearch_cluster_task_max_waiting_time_seconds{cluster="c",cluster_uuid="u"} 1.5"#.to_owned(),
        format!(r#"opensearch_node_role_bool{{{node},role="cluster_manager"}} 1.0"#),
        format!(r#"opensearch_node_role_bool{{{node},role="master"}} 0.0"#),
        format!(r"opensearch_indices_doc_number{{{node}}} 3.0"),
        format!(r"opensearch_indices_indexing_is_throttled_bool{{{node}}} 0.0"),
        format!(r"opensearch_indices_indexing_index_time_seconds{{{node}}} 0.25"),
        format!(r"opensearch_os_load_average_one_minute{{{node}}} 0.5"),
        format!(r#"opensearch_fs_path_total_bytes{{{node},path="/data",mount="",type=""}} 100.0"#),
        r#"opensearch_index_status{cluster="c",cluster_uuid="u",index="logs"} 1.0"#.to_owned(),
        r#"opensearch_index_shards_number{cluster="c",cluster_uuid="u",type="shards",index="logs"} 1.0"#.to_owned(),
        r#"opensearch_index_doc_number{cluster="c",cluster_uuid="u",index="logs",context="primaries"} 3.0"#
            .to_owned(),
        format!(r#"opensearch_version_info{{{node},version="3.10.1"}} 1.0"#),
    ] {
        assert!(text.lines().any(|got| got == line), "missing {line} in\n{text}");
    }
}

#[test]
fn a_figure_edgewit_does_not_have_is_left_out() {
    let text = scrape_text();

    assert!(!text.contains("opensearch_indices_store_size_bytes"));
    assert!(!text.contains("opensearch_os_mem_total_bytes"));
    assert!(!text.contains("opensearch_jvm_"));
}
