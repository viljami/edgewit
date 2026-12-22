//! A slow disk and a wrong clock under a node: a small library, `faults.c`, that every node preloads and that reads
//! what to do from a directory of the node's own. It needs no privileges and no tool beyond the C compiler that Rust
//! links with.

use std::{os::unix::fs::PermissionsExt, path::Path, process::Command, time::Duration};

use tempfile::TempDir;

use super::nodes::NAMES;

pub struct Faults {
    dir: TempDir,
}

impl Faults {
    /// Builds the library. No node has a fault yet.
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/edgewit/cluster/faults.c");
        let built = Command::new("cc")
            .args(["-shared", "-fPIC", "-O2", "-Wall", "-Werror", "-o"])
            .arg(dir.path().join("faults.so"))
            .arg(source)
            .output()
            .expect("run cc");
        assert!(
            built.status.success(),
            "cc failed: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let everyone = || PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(dir.path(), everyone()).unwrap();
        for name in NAMES {
            std::fs::create_dir(dir.path().join(name)).unwrap();
            std::fs::set_permissions(dir.path().join(name), everyone()).unwrap();
        }
        Self { dir }
    }

    /// What `docker run` needs for node `at` to have these faults.
    pub fn docker_args(&self, at: usize) -> Vec<String> {
        [
            "-v".to_owned(),
            format!("{}:/faults:ro", self.dir.path().display()),
            "-e".to_owned(),
            "LD_PRELOAD=/faults/faults.so".to_owned(),
            "-e".to_owned(),
            format!("FAULTS_DIR=/faults/{}", NAMES[at]),
        ]
        .into()
    }

    /// Every sync of a file on node `at` takes `delay` longer.
    pub fn slow_disk(&self, at: usize, delay: Duration) {
        self.set(at, "fsync_ms", &delay.as_millis().to_string());
    }

    /// The wall clock of node `at` is `seconds` ahead (behind when negative).
    pub fn skew_clock(&self, at: usize, seconds: i64) {
        self.set(at, "clock_s", &seconds.to_string());
    }

    fn set(&self, at: usize, file: &str, value: &str) {
        std::fs::write(self.dir.path().join(NAMES[at]).join(file), value).unwrap();
    }
}
