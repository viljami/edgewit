//! The image shuts down gracefully on SIGTERM and SIGINT (T-74, spec §2 C8).
//!
//! Edgewit runs as PID 1 in the image, and Linux drops SIGTERM and SIGINT for PID 1 without a handler: these tests
//! fail with a 10 s `docker stop` ending in SIGKILL (exit 137) until Edgewit handles them.

use std::time::Duration;

use tokio::{
    process::Command,
    time::{Instant, timeout},
};

use crate::container::Container;

/// How fast an idle container must be gone after the signal.
const STOP_BUDGET: Duration = Duration::from_secs(3);

/// A container from `EDGEWIT_IMAGE` with default settings that answers `GET /` with 200.
async fn serving_container() -> Container {
    let container = Container::start(&["-p", "127.0.0.1::9200"], &[]).await;
    assert_eq!(container.wait_for_root(9200).await, 200);
    container
}

async fn assert_logged_shutting_down(container: &Container) {
    let logs = container.logs().await;
    assert!(
        logs.contains("shutting down"),
        "no \"shutting down\" in the logs:\n{logs}"
    );
}

#[tokio::test]
async fn t74_ac5_docker_stop_exits_0_quickly() {
    let container = serving_container().await;

    let started = Instant::now();
    let output = Command::new("docker")
        .args(["stop", "-t", "10", &container.id])
        .output()
        .await
        .expect("run docker stop");
    let stopping = started.elapsed();

    assert!(
        output.status.success(),
        "docker stop failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stopping < STOP_BUDGET,
        "docker stop took {stopping:?}; logs:\n{}",
        container.logs().await
    );
    assert_eq!(container.exit_code().await, 0);
    assert_logged_shutting_down(&container).await;
}

#[tokio::test]
async fn t74_ac6_sigint_exits_0_quickly() {
    let container = serving_container().await;

    let output = Command::new("docker")
        .args(["kill", "--signal=SIGINT", &container.id])
        .output()
        .await
        .expect("run docker kill");
    assert!(
        output.status.success(),
        "docker kill failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let exited = timeout(
        STOP_BUDGET,
        Command::new("docker")
            .args(["wait", &container.id])
            .output(),
    )
    .await;

    assert!(
        exited.is_ok(),
        "the container still ran {STOP_BUDGET:?} after SIGINT; logs:\n{}",
        container.logs().await
    );
    assert_eq!(container.exit_code().await, 0);
    assert_logged_shutting_down(&container).await;
}
