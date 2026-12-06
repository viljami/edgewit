//! The image shuts down cleanly on SIGTERM and SIGINT, with edgewit itself as PID 1 (T-74, spec §2 C8).

use std::time::Duration;

use rstest::{fixture, rstest};
use tokio::time::{Instant, timeout};

use crate::container::Container;

/// AC5 and AC6: well under `docker stop -t 10`, so a SIGKILL after the grace period cannot pass.
const EXIT_BUDGET: Duration = Duration::from_secs(3);

/// A container from `EDGEWIT_IMAGE` with default settings (started as root) that already answers `GET /` with 200.
#[fixture]
async fn serving_container() -> Container {
    let container = Container::start(&["-p", "127.0.0.1::9200"], &[]).await;
    assert_eq!(container.wait_for_root(9200).await, 200);
    container
}

async fn exit_code(container: &Container) -> String {
    container
        .docker("inspect", &["--format", "{{.State.ExitCode}}"])
        .await
        .trim()
        .to_owned()
}

async fn assert_logged_shutting_down(container: &Container) {
    let logs = container.logs().await;
    assert!(
        logs.contains("shutting down"),
        "no \"shutting down\" in the logs:\n{logs}"
    );
}

#[rstest]
#[tokio::test]
async fn t74_ac5_docker_stop_exits_0_quickly(#[future(awt)] serving_container: Container) {
    let started = Instant::now();
    serving_container.docker("stop", &["-t", "10"]).await;
    let elapsed = started.elapsed();

    assert!(
        elapsed < EXIT_BUDGET,
        "docker stop took {elapsed:?}; logs:\n{}",
        serving_container.logs().await
    );
    assert_eq!(exit_code(&serving_container).await, "0");
    assert_logged_shutting_down(&serving_container).await;
}

#[rstest]
#[tokio::test]
async fn t74_ac6_sigint_exits_0_quickly(#[future(awt)] serving_container: Container) {
    serving_container.docker("kill", &["--signal=SIGINT"]).await;

    let waited = timeout(EXIT_BUDGET, serving_container.docker("wait", &[])).await;
    let Ok(wait_output) = waited else {
        panic!(
            "the container still runs {EXIT_BUDGET:?} after SIGINT; logs:\n{}",
            serving_container.logs().await
        );
    };
    assert_eq!(wait_output.trim(), "0");
    assert_eq!(exit_code(&serving_container).await, "0");
    assert_logged_shutting_down(&serving_container).await;
}

/// The id fields (real, effective, saved, fs) of the `field:` line of a `/proc/<pid>/status` file.
fn ids<'a>(status: &'a str, field: &str) -> Vec<&'a str> {
    status
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .unwrap_or_else(|| panic!("no {field} line in:\n{status}"))
        .split_whitespace()
        .collect()
}

#[rstest]
#[tokio::test]
async fn t74_ac7_pid_1_is_unprivileged_edgewit(#[future(awt)] serving_container: Container) {
    let comm = serving_container.exec(&["cat", "/proc/1/comm"]).await;
    let status = serving_container.exec(&["cat", "/proc/1/status"]).await;

    assert_eq!(comm.trim(), "edgewit");
    for field in ["Uid:", "Gid:"] {
        let ids = ids(&status, field);
        assert_eq!(ids.len(), 4, "{field} line in:\n{status}");
        assert!(
            ids.iter().all(|id| *id != "0"),
            "PID 1 runs with {field} {ids:?}"
        );
    }
}
