use rstest::rstest;
use serde_json::json;

use super::*;

fn config(dir: &Path) -> crate::config::Config {
    let env = vec![
        (
            "EDGEWIT_DATA_DIR".to_owned(),
            dir.to_str().unwrap().to_owned(),
        ),
        ("node.name".to_owned(), "edge-1".to_owned()),
        ("cluster.name".to_owned(), "logs".to_owned()),
    ];
    crate::config::load(Vec::<String>::new(), env).unwrap()
}

#[test]
fn ids_are_generated_once_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let first = Node::load(&config(dir.path())).unwrap();
    let second = Node::load(&config(dir.path())).unwrap();
    assert_eq!(
        (&first.cluster_uuid, &first.id),
        (&second.cluster_uuid, &second.id)
    );
    assert_ne!(first.cluster_uuid, first.id);
    assert_eq!(
        (first.name.as_str(), first.cluster_name.as_str()),
        ("edge-1", "logs")
    );
    assert!(dir.path().join(NODE_FILE).is_file());
}

/// `node.json` as a release wrote it, `version` left out for one that recorded none.
fn stored(version: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut ids = serde_json::json!({ "cluster_uuid": "c", "node_id": "n" });
    if let Some(version) = version {
        ids["version"] = version.into();
    }
    std::fs::write(dir.path().join(NODE_FILE), ids.to_string()).unwrap();
    dir
}

fn recorded(dir: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(dir.join(NODE_FILE)).unwrap()).unwrap()
}

#[rstest]
#[case::the_first_start(tempfile::tempdir().unwrap())]
#[case::a_release_that_recorded_no_version(stored(None))]
#[case::an_older_release(stored(Some("5.1.0")))]
#[case::the_same_release(stored(Some(edgewit_core::VERSION)))]
fn a_start_records_the_version_that_writes_the_data(#[case] dir: tempfile::TempDir) {
    claim(dir.path()).unwrap();
    assert_eq!(recorded(dir.path())["version"], edgewit_core::VERSION);
}

#[test]
fn an_upgrade_keeps_the_ids() {
    let dir = stored(None);
    claim(dir.path()).unwrap();
    let ids = recorded(dir.path());
    assert_eq!(
        (&ids["cluster_uuid"], &ids["node_id"]),
        (&"c".into(), &"n".into())
    );
}

#[rstest]
#[case::major("6.0.0", "5.9.9")]
#[case::minor_compared_as_a_number("5.10.0", "5.9.9")]
#[case::patch("5.1.10", "5.1.9")]
fn any_newer_version_is_refused(#[case] stored: &str, #[case] current: &str) {
    assert_eq!(
        check_version(stored, current).unwrap_err().to_string(),
        format!("cannot downgrade a node from version [{stored}] to version [{current}]")
    );
    check_version(current, stored).unwrap();
}

#[test]
fn a_version_that_cannot_be_read_is_refused() {
    assert_eq!(
        check_version("next", "5.1.0").unwrap_err().to_string(),
        "node.json has an unknown version [next]"
    );
}

#[test]
fn roles_render_as_opensearch_abbreviates_and_names_them() {
    let node = Node {
        roles: ["master", "data", "ingest", "data"]
            .map(str::to_owned)
            .to_vec(),
        ..Node::default()
    };
    assert_eq!(node.role_letters(), "dim");
    assert_eq!(node.sorted_roles(), ["cluster_manager", "data", "ingest"]);
}

#[test]
fn an_unspecified_bind_address_is_published_as_loopback() {
    let node = Node {
        bind: SocketAddr::from(([0, 0, 0, 0], 9201)),
        ..Node::default()
    };
    assert_eq!(node.publish_address().to_string(), "127.0.0.1:9201");
}

/// The directory of `geoip` databases that `config` gives shows in what a pipeline can open.
#[test]
fn geoip_databases_are_in_the_data_directory_or_where_the_config_says() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(dir.path());
    let default = dir.path().join("ingest-geoip");
    std::fs::create_dir(&default).unwrap();
    std::fs::write(default.join("a.mmdb"), "no database").unwrap();
    let refused = |config: &crate::config::Config| {
        let body = json!({"processors": [{"geoip": {"field": "ip", "database_file": "a.mmdb"}}]});
        super::pipelines(config)
            .parse("p", &body)
            .unwrap_err()
            .reason
    };
    assert!(refused(&config).contains("cannot read"));
    config.ingest.geoip.database_path = Some(dir.path().to_owned());
    assert!(refused(&config).contains("doesn't exist"));
}
