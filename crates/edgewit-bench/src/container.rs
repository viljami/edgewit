//! The benchmarked container: the image on a fresh named volume, removed with its volume on drop.

use std::{error::Error, process::Command};

pub struct Container {
    id: String,
    volume: String,
}

impl Container {
    pub fn start(image: &str) -> Result<Self, Box<dyn Error>> {
        let volume = docker(&["volume", "create"])?;
        let mount = format!("{volume}:/data");
        // Security off, as in the comparison's compose file: the benchmark measures search, not login checks.
        let args = [
            "run",
            "-d",
            "-e",
            "DISABLE_SECURITY_PLUGIN=true",
            "-v",
            &mount,
            "-p",
            "127.0.0.1::9200",
            image,
        ];
        let id = docker(&args).inspect_err(|_| {
            let _ = docker(&["volume", "rm", "-f", &volume]);
        })?;
        Ok(Self { id, volume })
    }

    /// The loopback host port the container's 9200 is published on.
    pub fn port(&self) -> Result<u16, Box<dyn Error>> {
        let mapping = docker(&["port", &self.id, "9200/tcp"])?;
        let port = mapping
            .lines()
            .next()
            .and_then(|line| line.rsplit(':').next())
            .ok_or_else(|| format!("no port in {mapping:?}"))?;
        Ok(port.parse()?)
    }

    /// `docker exec` stdout.
    pub fn exec(&self, command: &[&str]) -> Result<String, Box<dyn Error>> {
        let mut args = vec!["exec", self.id.as_str()];
        args.extend_from_slice(command);
        docker(&args)
    }

    /// The data directory's size on disk, in bytes (`du -sb`).
    pub fn disk_bytes(&self) -> Result<u64, Box<dyn Error>> {
        let du = self.exec(&["du", "-sb", "/data"])?;
        let bytes = du
            .split_whitespace()
            .next()
            .ok_or_else(|| format!("no size in {du:?}"))?;
        Ok(bytes.parse()?)
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        let _ = docker(&["rm", "-f", &self.id]);
        let _ = docker(&["volume", "rm", "-f", &self.volume]);
    }
}

/// Runs `docker args…` and returns its trimmed stdout.
pub fn docker(args: &[&str]) -> Result<String, Box<dyn Error>> {
    let output = Command::new("docker").args(args).output()?;
    if !output.status.success() {
        return Err(format!(
            "docker {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}
