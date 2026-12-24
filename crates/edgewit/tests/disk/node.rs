//! A single node with `disk.c` preloaded, killed and started again on the same data directory.

use std::{
    fs,
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

use serde_json::Value;
use tempfile::TempDir;

use crate::calls::Call;

const DEADLINE: Duration = Duration::from_secs(30);

pub struct Node {
    child: Child,
    address: SocketAddr,
    /// Holds the library, its calls and the data directory.
    dir: TempDir,
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Builds `disk.c` in `dir` with the C compiler Rust links with.
fn library(dir: &Path) -> PathBuf {
    let library = dir.join("disk.so");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/disk/disk.c");
    let built = Command::new("cc")
        .args([
            "-shared", "-fPIC", "-O2", "-Wall", "-Wextra", "-Werror", "-o",
        ])
        .args([&library, &source])
        .output()
        .expect("run cc");
    assert!(
        built.status.success(),
        "cc failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    library
}

/// The binary on `address` with its data in `dir`.
fn command(dir: &Path, address: SocketAddr) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_edgewit"));
    command
        .env_clear()
        .env("LD_PRELOAD", dir.join("disk.so"))
        .env("DISK_DIR", dir)
        .env("DISABLE_SECURITY_PLUGIN", "true")
        .env("EDGEWIT_DATA_DIR", dir.join("data"))
        .env("EDGEWIT_PATH__REPO", dir.join("backups"))
        .env("EDGEWIT_BIND", address.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    command
}

/// Starts the binary on a free port with its data in `dir`, trying another port when one is taken meanwhile.
fn spawn(dir: &Path) -> (Child, SocketAddr) {
    for _ in 0..5 {
        let address = SocketAddr::from(([127, 0, 0, 1], edgewit_testkit_ports::free_port()));
        let mut child = command(dir, address)
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn edgewit");
        let started = Instant::now();
        while child.try_wait().expect("child status").is_none() {
            let health = request(address, "GET", "/_cluster/health", "");
            // An answer of 503, before the node knows its state, has a number for its status.
            let is_up = |body: &Value| body["status"] == "green" || body["status"] == "yellow";
            if health.is_some_and(|(_, body)| is_up(&body)) {
                return (child, address);
            }
            assert!(started.elapsed() < DEADLINE, "edgewit did not recover");
            sleep(Duration::from_millis(50));
        }
    }
    panic!("edgewit did not start");
}

fn request(address: SocketAddr, method: &str, path: &str, body: &str) -> Option<(u16, Value)> {
    let mut stream = TcpStream::connect(address).ok()?;
    stream.set_read_timeout(Some(DEADLINE)).ok()?;
    write!(
        stream,
        "{method} {path} HTTP/1.0\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    )
    .ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    let status = answer.split(' ').nth(1)?.parse().ok()?;
    let (_, body) = answer.split_once("\r\n\r\n")?;
    Some((status, serde_json::from_str(body).unwrap_or(Value::Null)))
}

impl Node {
    pub fn start() -> Self {
        let dir = tempfile::tempdir().expect("dir");
        library(dir.path());
        fs::create_dir(dir.path().join("data")).expect("data dir");
        let (child, address) = spawn(dir.path());
        Self {
            child,
            address,
            dir,
        }
    }

    pub fn kill(&mut self) {
        self.child.kill().expect("kill");
        self.child.wait().expect("wait");
    }

    /// The one write-ahead log file of the node.
    pub fn wal(&self) -> PathBuf {
        let mut dirs = vec![self.dir.path().join("data")];
        let mut found = Vec::new();
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).expect("directory") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|suffix| suffix == "wal") {
                    found.push(path);
                }
            }
        }
        assert_eq!(found.len(), 1, "{found:?}");
        found.remove(0)
    }

    /// What a killed node says on a start that must end by itself.
    pub fn refusal_to_start(&mut self) -> String {
        self.child = command(self.dir.path(), self.address)
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn edgewit");
        let started = Instant::now();
        while self.child.try_wait().expect("child status").is_none() {
            assert!(started.elapsed() < DEADLINE, "edgewit goes on running");
            sleep(Duration::from_millis(50));
        }
        let mut said = String::new();
        let mut stderr = self.child.stderr.take().expect("stderr");
        stderr.read_to_string(&mut said).expect("text");
        said
    }

    /// `kill -9`, then a start on what is on disk.
    pub fn kill_and_start(&mut self) {
        self.kill();
        self.start_again();
    }

    pub fn start_again(&mut self) {
        (self.child, self.address) = spawn(self.dir.path());
    }

    pub fn send(&self, method: &str, path: &str, body: &str) -> (u16, Value) {
        request(self.address, method, path, body).unwrap_or_else(|| panic!("no answer to {path}"))
    }

    /// The answer of a request that must succeed.
    pub fn ok(&self, method: &str, path: &str, body: &str) -> Value {
        let (status, answer) = self.send(method, path, body);
        assert!(
            (200..300).contains(&status),
            "{method} {path}: {status} {answer}"
        );
        answer
    }

    /// Whether every write to a file fails from now on.
    pub fn disk_full(&self, full: bool) {
        let switch = self.dir.path().join("full");
        if full {
            fs::write(switch, "").expect("fill the disk");
        } else {
            fs::remove_file(switch).expect("free the disk");
        }
    }

    /// Every call on the data directory so far; the directory itself has the empty path.
    pub fn calls(&self) -> Vec<Call> {
        let data = self.dir.path().join("data");
        // The node's own threads go on: a line it is writing has no end yet, and would name half a path.
        fs::read_to_string(self.dir.path().join("calls"))
            .expect("calls")
            .split_inclusive('\n')
            .filter_map(|line| line.strip_suffix('\n'))
            .filter_map(|line| {
                let (kind, path) = line.split_once(' ')?;
                let below = Path::new(path).strip_prefix(&data).ok()?;
                Some(Call {
                    kind: kind.to_owned(),
                    path: below.to_str()?.to_owned(),
                })
            })
            .collect()
    }
}
