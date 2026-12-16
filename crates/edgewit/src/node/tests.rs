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
