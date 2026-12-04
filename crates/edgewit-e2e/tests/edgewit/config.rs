//! The released image honours defaults, the config file and the environment like the binary does (spec §6).
//!
//! Each test starts its own container from `EDGEWIT_IMAGE`, publishing container ports to random loopback host
//! ports: the shared e2e container already holds host port 9200, and the tests may run in parallel.

use std::{
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
    time::Duration,
};

use edgewit_e2e::edgewit_image;
use rstest::{fixture, rstest};
use tempfile::TempDir;
use tokio::{
    process::Command,
    time::{Instant, sleep},
};

/// Startup budget for a fresh container, generous for slow CI runners.
const STARTUP: Duration = Duration::from_secs(30);

/// Where [`config_dir`] is mounted in the container.
const CONFIG_PATH: &str = "/config/edgewit.toml";

/// A running container, removed on drop so a failing test leaves nothing behind.
struct Container {
    id: String,
}

impl Container {
    /// `docker run -d <docker_args> $EDGEWIT_IMAGE <command>`.
    async fn start(docker_args: &[&str], command: &[&str]) -> Self {
        let output = Command::new("docker")
            .args(["run", "-d"])
            .args(docker_args)
            .arg(edgewit_image())
            .args(command)
            .output()
            .await
            .expect("run docker");
        assert!(
            output.status.success(),
            "docker run failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let id = String::from_utf8(output.stdout)
            .expect("utf-8 container id")
            .trim()
            .to_owned();
        Self { id }
    }

    /// The loopback host port that `container_port` is published on.
    async fn host_port(&self, container_port: u16) -> u16 {
        let output = Command::new("docker")
            .args(["port", &self.id, &format!("{container_port}/tcp")])
            .output()
            .await
            .expect("run docker port");
        let mapping = String::from_utf8_lossy(&output.stdout);
        mapping
            .lines()
            .next()
            .and_then(|line| line.rsplit_once(':'))
            .and_then(|(_, port)| port.trim().parse().ok())
            .unwrap_or_else(|| panic!("{container_port}/tcp is not published: {mapping:?}"))
    }

    /// Everything the container wrote to stdout and stderr so far.
    async fn logs(&self) -> String {
        let output = Command::new("docker")
            .args(["logs", &self.id])
            .output()
            .await
            .expect("run docker logs");
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    }

    /// Polls `GET /` on the host port of `container_port` until it answers, and returns the status code.
    async fn wait_for_root(&self, container_port: u16) -> u16 {
        let url = format!("http://127.0.0.1:{}/", self.host_port(container_port).await);
        let started = Instant::now();
        loop {
            if let Ok(response) = reqwest::get(&url).await {
                return response.status().as_u16();
            }
            assert!(
                started.elapsed() < STARTUP,
                "GET / on container port {container_port} did not answer within {STARTUP:?}; logs:\n{}",
                self.logs().await
            );
            sleep(Duration::from_millis(200)).await;
        }
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        let _ = std::process::Command::new("docker")
            .args(["rm", "-f", &self.id])
            .output();
    }
}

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
