use edgewit_core::{catalog::Catalog, engine::Engine};

use super::*;
use crate::{cluster::Cluster, node::Node};

/// A node whose cluster has not formed: Raft refuses what it proposes, as it does on a manager that has just lost its
/// election.
async fn alone(dir: &std::path::Path) -> Context {
    let env = [(
        "EDGEWIT_DATA_DIR".to_owned(),
        dir.to_str().unwrap().to_owned(),
    )];
    let config = crate::config::load(Vec::<String>::new(), env).unwrap();
    let node = Arc::new(Node::load(&config).unwrap());
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    let engine = Arc::new(Engine::new(catalog, dir, 15_000_000));
    engine.recover().unwrap();
    let transport = ([127, 0, 0, 1], 9300).into();
    let cluster = Cluster::start(&config, &node, transport, None)
        .await
        .unwrap();
    let inner = crate::app_in_cluster(
        Arc::clone(&engine),
        Arc::clone(&node),
        Some(Arc::clone(&cluster)),
    );
    Context {
        cluster,
        engine,
        node,
        inner,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_raft_refused_is_left_to_the_next_manager() {
    let dir = tempfile::tempdir().unwrap();
    let context = alone(dir.path()).await;
    let request = Request::builder()
        .method(Method::PUT)
        .uri("/logs")
        .body(Body::empty())
        .unwrap();

    let response = as_manager(&context, request).await;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let answered = unless_refused(response).await;
    assert!(answered.is_none(), "{answered:?}");
}

/// The first template of a cluster makes a file that the cluster state does not hold yet.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_the_cluster_did_not_commit_leaves_no_new_metadata_file() {
    let dir = tempfile::tempdir().unwrap();
    let context = alone(dir.path()).await;
    let mut state = (*context.cluster.state()).clone();
    state
        .metadata
        .files
        .insert("cluster_settings.json".to_owned(), "{}".to_owned());
    let request = Request::builder()
        .method(Method::PUT)
        .uri("/_index_template/logs")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"index_patterns": ["logs-*"]}"#))
        .unwrap();
    let made = run_here(&context, request).await;
    assert_eq!(made.status(), StatusCode::OK);
    let matching = || {
        context
            .engine
            .templates()
            .matching("logs-1", false)
            .unwrap()
    };
    assert!(matching().is_some());

    crate::cluster::sync::restore(&context.cluster, &context.engine, &context.node, &state);

    assert!(!dir.path().join("templates.json").exists());
    assert!(matching().is_none());
}

/// Nothing is in the cluster state yet to put back, so the client's next try has to find the node as it was.
#[tokio::test(flavor = "multi_thread")]
async fn the_first_change_of_a_cluster_is_undone_when_raft_refuses_it() {
    let dir = tempfile::tempdir().unwrap();
    let context = alone(dir.path()).await;
    let settings = r#"{"persistent": {}}"#;
    std::fs::write(dir.path().join("cluster_settings.json"), settings).unwrap();
    let create = || {
        Request::builder()
            .method(Method::PUT)
            .uri("/logs")
            .body(Body::empty())
            .unwrap()
    };

    let first = as_manager(&context, create()).await;
    let left = context.engine.catalog().list().len();
    let second = as_manager(&context, create()).await;

    assert_eq!(first.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(left, 0);
    assert_eq!(second.status(), StatusCode::SERVICE_UNAVAILABLE);
    let brought = std::fs::read_to_string(dir.path().join("cluster_settings.json")).unwrap();
    assert_eq!(brought, settings);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_node_brought_along_stays_when_raft_refuses_it() {
    let dir = tempfile::tempdir().unwrap();
    let context = alone(dir.path()).await;
    let file = dir.path().join("cluster_settings.json");
    std::fs::write(&file, "{}").unwrap();

    let published =
        crate::cluster::sync::publish(&context.cluster, &context.engine, &context.node).await;

    assert!(published.is_err());
    assert!(file.exists());
}
