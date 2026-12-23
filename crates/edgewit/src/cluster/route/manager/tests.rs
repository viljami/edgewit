use axum::http::Method;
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

    let response = change(&context, request).await;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let answered = unless_refused(response).await;
    assert!(answered.is_none(), "{answered:?}");
}
