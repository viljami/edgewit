//! Containers on the host network, removed when dropped, that a test can `kill -9` and start again.

use tokio::process::Command;

/// A free loopback port for a container on the host network.
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

pub struct Container {
    id: String,
    name: &'static str,
}

impl Container {
    /// `docker run -d --network host <args…>`; `name` labels its logs.
    pub async fn run(name: &'static str, args: &[String]) -> Self {
        let output = Command::new("docker")
            .args(["run", "-d", "--network", "host"])
            .args(args)
            .output()
            .await
            .expect("run docker");
        assert!(
            output.status.success(),
            "docker run {name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Self {
            id: String::from_utf8(output.stdout).unwrap().trim().to_owned(),
            name,
        }
    }

    /// SIGKILL, as `kill -9` or a power loss.
    pub async fn kill(&self) {
        self.docker("kill").await;
    }

    /// Starts the killed container again, with the same file system.
    pub async fn start(&self) {
        self.docker("start").await;
    }

    async fn docker(&self, command: &str) {
        let output = Command::new("docker")
            .args([command, &self.id])
            .output()
            .await
            .expect("run docker");
        assert!(
            output.status.success(),
            "docker {command} {}: {}",
            self.name,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// The last lines the container wrote, for a failure message.
    pub async fn logs(&self) -> String {
        let output = Command::new("docker")
            .args(["logs", "--tail", "60", &self.id])
            .output()
            .await
            .expect("run docker logs");
        format!(
            "--- {} ---\n{}{}",
            self.name,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        let _ = std::process::Command::new("docker")
            .args(["rm", "-f", &self.id])
            .output();
    }
}
