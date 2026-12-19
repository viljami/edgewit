//! The released image honours defaults, the config file and the environment like the binary does (spec §6).
//!
//! Each test starts its own container from `EDGEWIT_IMAGE`.

use std::{
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
};

use rstest::{fixture, rstest};
use tempfile::TempDir;

use crate::container::Container;

/// Where [`config_dir`] is mounted in the container.
const CONFIG_PATH: &str = "/config/edgewit.toml";

/// A host directory holding `edgewit.toml` with `bind = "0.0.0.0:9300"`, for mounting at `/config`.
#[fixture]
fn config_dir() -> TempDir {
    let dir = tempfile::tempdir().expect("create temp dir");
    let file = dir.path().join("edgewit.toml");
    fs::write(&file, "bind = \"0.0.0.0:9300\"\n").expect("write config file");
    // The container drops to the unprivileged `edgewit` user, which cannot read a 0700 temp dir on Linux.
    fs::set_permissions(dir.path(), Permissions::from_mode(0o755)).expect("chmod config dir");
    fs::set_permissions(&file, Permissions::from_mode(0o644)).expect("chmod config file");
    dir
}

fn config_mount(dir: &TempDir) -> String {
    format!("{}:/config:ro", dir.path().display())
}

#[tokio::test]
async fn t001_ac16_image_defaults_listen_on_9200_and_log_it() {
    let container = Container::start(&["-p", "127.0.0.1::9200"], &[]).await;

    assert_eq!(container.wait_for_root(9200).await, 200);
    let logs = container.logs().await;
    assert!(
        logs.lines()
            .any(|line| line.contains("INFO") && line.contains("listening on 0.0.0.0:9200")),
        "no info line \"listening on 0.0.0.0:9200\" in the logs:\n{logs}"
    );
}

#[rstest]
#[tokio::test]
async fn t001_ac17_config_file_by_flag_moves_the_listener(config_dir: TempDir) {
    let mount = config_mount(&config_dir);
    let container = Container::start(
        &[
            "-v",
            &mount,
            "-p",
            "127.0.0.1::9300",
            "-p",
            "127.0.0.1::9200",
        ],
        &["--config", CONFIG_PATH],
    )
    .await;

    assert_eq!(container.wait_for_root(9300).await, 200);
    // Docker's port proxy accepts the host connection and drops it when nothing listens in the container.
    let url = format!("http://127.0.0.1:{}/", container.host_port(9200).await);
    let on_9200 = reqwest::get(&url).await;
    assert!(
        on_9200.is_err(),
        "something answers on 9200 in the container: {on_9200:?}"
    );
}

#[rstest]
#[tokio::test]
async fn t001_ac18_env_bind_overrides_file_from_edgewit_config(config_dir: TempDir) {
    let mount = config_mount(&config_dir);
    let config_env = format!("EDGEWIT_CONFIG={CONFIG_PATH}");
    let container = Container::start(
        &[
            "-v",
            &mount,
            "-e",
            &config_env,
            "-e",
            "EDGEWIT_BIND=0.0.0.0:9400",
            "-p",
            "127.0.0.1::9400",
        ],
        &[],
    )
    .await;

    assert_eq!(container.wait_for_root(9400).await, 200);
}

/// The OpenSearch image's own variables, whose names are not shell identifiers, reach Edgewit through the image's
/// entrypoint (ADR 0019), and security turned off on a reachable address is warned about.
#[tokio::test]
async fn opensearch_variables_reach_the_server_through_the_entrypoint() {
    let container = Container::start(
        &[
            "-e",
            "cluster.name=from-opensearch-variable",
            "-p",
            "127.0.0.1::9200",
        ],
        &[],
    )
    .await;
    assert_eq!(container.wait_for_root(9200).await, 200);
    let base = format!("http://127.0.0.1:{}", container.host_port(9200).await);

    let root: serde_json::Value = reqwest::get(format!("{base}/"))
        .await
        .expect("GET /")
        .json()
        .await
        .expect("json");

    assert_eq!(root["cluster_name"], "from-opensearch-variable");
    let logs = container.logs().await;
    assert!(
        logs.lines().any(|line| line.contains("WARN")
            && line.ends_with(
                "security is off and 0.0.0.0:9200 is not a loopback address: anyone who can reach it can read \
                 and change every index"
            )),
        "{logs}"
    );
}
