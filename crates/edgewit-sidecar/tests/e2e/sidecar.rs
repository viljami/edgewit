//! This crate's `edgewit-sidecar` binary as a local process that the test can `kill -9` and start again.

use std::{fs::File, path::PathBuf, process::Stdio};

use tokio::{
    process::{Child, Command},
    sync::Mutex,
};

use crate::edgewit::Edgewit;

pub struct Sidecar {
    command: Vec<String>,
    env: Vec<(String, String)>,
    log: PathBuf,
    child: Mutex<Child>,
    _dir: tempfile::TempDir,
}

impl Sidecar {
    /// `edgewit-sidecar <source>` writing to `index`, with small batches so that a crash lands mid-stream.
    pub fn start(source: &str, edgewit: &Edgewit, index: &str, env: &[(&str, String)]) -> Self {
        let mut all = vec![
            ("EDGEWIT_URL".to_owned(), edgewit.url.clone()),
            ("EDGEWIT_INDEX".to_owned(), index.to_owned()),
            ("SIDECAR_BATCH_DOCS".to_owned(), "10".to_owned()),
            ("SIDECAR_BATCH_WAIT_MS".to_owned(), "20".to_owned()),
        ];
        all.extend(
            env.iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone())),
        );
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("sidecar.log");
        let command = vec![
            env!("CARGO_BIN_EXE_edgewit-sidecar").to_owned(),
            source.to_owned(),
        ];
        let child = spawn(&command, &all, &log);
        Self {
            command,
            env: all,
            log,
            child: Mutex::new(child),
            _dir: dir,
        }
    }

    /// SIGKILL, as `kill -9`.
    pub async fn kill(&self) {
        let mut child = self.child.lock().await;
        child.kill().await.expect("kill the sidecar");
    }

    /// Starts the sidecar again with the same configuration.
    pub async fn restart(&self) {
        *self.child.lock().await = spawn(&self.command, &self.env, &self.log);
    }

    /// The last lines the sidecar wrote, for a failure message.
    pub fn logs(&self) -> String {
        let log = std::fs::read_to_string(&self.log).unwrap_or_default();
        let lines: Vec<&str> = log.lines().collect();
        format!(
            "--- sidecar ---\n{}",
            lines[lines.len().saturating_sub(60)..].join("\n")
        )
    }
}

fn spawn(command: &[String], env: &[(String, String)], log: &PathBuf) -> Child {
    let output = File::options().create(true).append(true).open(log).unwrap();
    Command::new(&command[0])
        .args(&command[1..])
        .envs(env.iter().cloned())
        .stdout(Stdio::null())
        .stderr(output)
        .kill_on_drop(true)
        .spawn()
        .expect("start edgewit-sidecar")
}
