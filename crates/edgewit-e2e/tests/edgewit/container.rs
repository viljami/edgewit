//! Containers started from `EDGEWIT_IMAGE` by tests that need their own instance (config, shutdown).
//!
//! Container ports go to random loopback host ports: the shared e2e container already holds host port 9200, and the
//! tests may run in parallel.

use std::time::Duration;

use edgewit_e2e::edgewit_image;
use tokio::{
    process::Command,
    time::{Instant, sleep},
};

/// Startup budget for a fresh container, generous for slow CI runners.
const STARTUP: Duration = Duration::from_secs(30);

/// How long Docker may take to show a line that the container wrote.
const LOGGED: Duration = Duration::from_secs(10);

/// A running container, removed on drop so a failing test leaves nothing behind.
pub struct Container {
    id: String,
}

impl Container {
    /// `docker run -d -e DISABLE_SECURITY_PLUGIN=true <docker_args> $EDGEWIT_IMAGE <command>`: security off, as the
    /// tests of everything but security want it.
    pub async fn start(docker_args: &[&str], command: &[&str]) -> Self {
        let args = [&["-e", "DISABLE_SECURITY_PLUGIN=true"], docker_args].concat();
        Self::secured(&args, command).await
    }

    /// `docker run -d <docker_args> $EDGEWIT_IMAGE <command>`: the image's own default, security on.
    pub async fn secured(docker_args: &[&str], command: &[&str]) -> Self {
        Self::of(&edgewit_image(), docker_args, command).await
    }

    /// `docker run -d <docker_args> <image> <command>`, for a test that also runs an image other than its own.
    pub async fn of(image: &str, docker_args: &[&str], command: &[&str]) -> Self {
        let output = Command::new("docker")
            .args(["run", "-d"])
            .args(docker_args)
            .arg(image)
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

    /// `docker <command> <args…> <container id>`, asserting success, and its stdout.
    pub async fn docker(&self, command: &str, args: &[&str]) -> String {
        let output = Command::new("docker")
            .arg(command)
            .args(args)
            .arg(&self.id)
            .output()
            .await
            .unwrap_or_else(|err| panic!("run docker {command}: {err}"));
        assert!(
            output.status.success(),
            "docker {command} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    /// `docker exec <container id> <command…>`, asserting success, and its stdout.
    pub async fn exec(&self, command: &[&str]) -> String {
        let output = Command::new("docker")
            .arg("exec")
            .arg(&self.id)
            .args(command)
            .output()
            .await
            .expect("run docker exec");
        assert!(
            output.status.success(),
            "docker exec {command:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    /// The loopback host port that `container_port` is published on.
    pub async fn host_port(&self, container_port: u16) -> u16 {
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
    pub async fn logs(&self) -> String {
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

    /// The logs, once one of their lines is `wanted`: Docker shows a line a moment after the container wrote it, which
    /// can be after the answer to a request that came later.
    pub async fn logs_with(&self, wanted: impl Fn(&str) -> bool) -> String {
        let started = Instant::now();
        loop {
            let logs = self.logs().await;
            if logs.lines().any(&wanted) {
                return logs;
            }
            assert!(
                started.elapsed() < LOGGED,
                "the line is not in the logs after {LOGGED:?}:\n{logs}"
            );
            sleep(Duration::from_millis(50)).await;
        }
    }

    /// Polls `GET /` on the host port of `container_port` until it answers, and returns the status code.
    pub async fn wait_for_root(&self, container_port: u16) -> u16 {
        self.wait_for_root_within(container_port, STARTUP).await
    }

    /// As [`Container::wait_for_root`], for an image that takes longer to start.
    pub async fn wait_for_root_within(&self, container_port: u16, startup: Duration) -> u16 {
        let url = format!("http://127.0.0.1:{}/", self.host_port(container_port).await);
        let started = Instant::now();
        loop {
            if let Ok(response) = reqwest::get(&url).await {
                return response.status().as_u16();
            }
            assert!(
                started.elapsed() < startup,
                "GET / on container port {container_port} did not answer within {startup:?}; logs:\n{}",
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
