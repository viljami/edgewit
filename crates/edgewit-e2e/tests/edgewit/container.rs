//! A container started from `EDGEWIT_IMAGE` for one test, with the docker calls the tests share.
//!
//! Containers publish their ports to random loopback host ports: the shared e2e container already holds host port
//! 9200, and the tests may run in parallel.

use std::time::Duration;

use edgewit_e2e::edgewit_image;
use tokio::{
    process::Command,
    time::{Instant, sleep},
};

/// Startup budget for a fresh container, generous for slow CI runners.
const STARTUP: Duration = Duration::from_secs(30);

/// A running container, removed on drop so a failing test leaves nothing behind.
pub(crate) struct Container {
    pub(crate) id: String,
}

impl Container {
    /// `docker run -d <docker_args> $EDGEWIT_IMAGE <command>`.
    pub(crate) async fn start(docker_args: &[&str], command: &[&str]) -> Self {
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
    pub(crate) async fn host_port(&self, container_port: u16) -> u16 {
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
    pub(crate) async fn logs(&self) -> String {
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
    pub(crate) async fn wait_for_root(&self, container_port: u16) -> u16 {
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

    /// `State.ExitCode` from `docker inspect`.
    pub(crate) async fn exit_code(&self) -> i64 {
        let output = Command::new("docker")
            .args(["inspect", "--format", "{{.State.ExitCode}}", &self.id])
            .output()
            .await
            .expect("run docker inspect");
        let code = String::from_utf8_lossy(&output.stdout);
        code.trim()
            .parse()
            .unwrap_or_else(|_| panic!("no exit code from docker inspect: {code:?}"))
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        let _ = std::process::Command::new("docker")
            .args(["rm", "-f", &self.id])
            .output();
    }
}
