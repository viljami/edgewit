//! `encryption.key_file` (ADR 0160): the built binary encrypts everything in `data_dir`, opens it again with the same
//! key only, and says what is wrong otherwise.

use std::{
    fs::{self, Permissions},
    io::{Read, Write},
    net::TcpStream,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use rstest::{fixture, rstest};
use tempfile::TempDir;

/// Obviously fake keys: one byte, 32 times.
fn key(byte: u8) -> String {
    format!("{byte:02x}").repeat(32)
}

/// A directory with a `data_dir`, `data`, and a key file, `key`.
struct Place(TempDir);

impl Place {
    fn at(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    /// Writes a file only its owner can read.
    fn write_key(&self, name: &str, text: &str) {
        fs::write(self.at(name), text).expect("write a key file");
        fs::set_permissions(self.at(name), Permissions::from_mode(0o600)).expect("set its mode");
    }

    /// Edgewit on this place's `data_dir`, with the key file `key` if it is given.
    fn command(&self, key: Option<&str>) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_edgewit"));
        command
            .env_clear()
            .env("EDGEWIT_DATA_DIR", self.at("data"))
            .env("EDGEWIT_BIND", "127.0.0.1:0")
            .env("DISABLE_SECURITY_PLUGIN", "true");
        if let Some(name) = key {
            command.env("EDGEWIT_ENCRYPTION__KEY_FILE", self.at(name));
        }
        command
    }

    /// What a start that fails says.
    fn refusal(&self, mut command: Command) -> String {
        let output = command.output().expect("run edgewit");
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(1), "stderr: {stderr}");
        stderr.replace(&self.0.path().display().to_string(), "DIR")
    }

    /// The files in `data_dir` whose content `test` picks.
    fn files(&self, test: impl Fn(&[u8]) -> bool) -> Vec<String> {
        self.files_in("data", test)
    }

    /// The files in the directory `name` whose content `test` picks.
    fn files_in(&self, name: &str, test: impl Fn(&[u8]) -> bool) -> Vec<String> {
        let mut found = Vec::new();
        let mut pending = vec![self.at(name)];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(dir).expect("list a directory") {
                let path = entry.expect("read an entry").path();
                if path.is_dir() {
                    pending.push(path);
                } else if test(&fs::read(&path).expect("read a file")) {
                    let name = path.strip_prefix(self.at(name)).expect("in the directory");
                    found.push(name.display().to_string());
                }
            }
        }
        found.sort();
        found
    }

    /// The files in `data_dir` that hold `text`.
    fn holding(&self, text: &str) -> Vec<String> {
        self.files(|bytes| {
            bytes
                .windows(text.len())
                .any(|part| part == text.as_bytes())
        })
    }

    /// Every file but the keys and the node's version is encrypted, or empty.
    fn assert_encrypted(&self) {
        assert_eq!(self.holding("secret"), [""; 0]);
        let plain = self.files(|bytes| !bytes.is_empty() && !bytes.starts_with(b"EDGEWIT\x01"));
        assert_eq!(plain, ["encryption.json", "node.json"]);
    }
}

#[fixture]
fn place() -> Place {
    let place = Place(tempfile::tempdir().expect("create temp dir"));
    place.write_key("key", &key(7));
    place
}

/// A running Edgewit, killed when dropped.
struct Running {
    child: Child,
    port: u16,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Starts `command` on a free port and waits until it has recovered.
fn start(mut command: Command) -> Running {
    let port = edgewit_testkit_ports::free_port();
    let child = command
        .env("EDGEWIT_BIND", format!("127.0.0.1:{port}"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start edgewit");
    let running = Running { child, port };
    let started = Instant::now();
    // The replica of an index has no node, so its health is yellow at best.
    while !["green", "yellow"].iter().any(|status| {
        running
            .request("GET", "/_cluster/health", "")
            .contains(status)
    }) {
        assert!(started.elapsed() < Duration::from_secs(20), "not ready");
        std::thread::sleep(Duration::from_millis(50));
    }
    running
}

impl Running {
    /// The answer to a request, or nothing while the server does not listen.
    fn request(&self, method: &str, path: &str, body: &str) -> String {
        let Ok(mut stream) = TcpStream::connect(("127.0.0.1", self.port)) else {
            return String::new();
        };
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .expect("send a request");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("read an answer");
        answer
    }

    /// Writes one document and what a node keeps besides documents, every name and value of it a `secret`.
    fn fill(&self) {
        for (path, body) in [
            (
                "/_cluster/settings",
                r#"{"persistent":{"cluster.routing.allocation.exclude._name":"secretnode"}}"#,
            ),
            (
                "/_ingest/pipeline/secretpipeline",
                r#"{"processors":[{"set":{"field":"a","value":"secretvalue"}}]}"#,
            ),
            (
                "/_synonyms/secretset",
                r#"{"synonyms_set":[{"id":"a","synonyms":"secretword, b"}]}"#,
            ),
            (
                "/_index_template/secrettemplate",
                r#"{"index_patterns":["secret*"]}"#,
            ),
            ("/secretindex/_doc/1", r#"{"secretfield":"secretvalue"}"#),
        ] {
            let answer = self.request("PUT", path, body);
            assert!(answer.starts_with("HTTP/1.1 20"), "{path}: {answer}");
        }
    }

    fn assert_filled(&self) {
        for (path, text) in [
            ("/_cluster/settings", "secretnode"),
            ("/_ingest/pipeline/secretpipeline", "secretvalue"),
            ("/_synonyms/secretset", "secretword"),
            ("/_index_template/secrettemplate", "secret*"),
            (
                "/secretindex/_search?q=secretfield:secretvalue",
                r#""_id":"1""#,
            ),
        ] {
            let answer = self.request("GET", path, "");
            assert!(answer.contains(text), "{path}: {answer}");
        }
    }
}

#[rstest]
fn a_new_node_writes_nothing_readable_and_survives_a_crash(place: Place) {
    let node = start(place.command(Some("key")));
    node.fill();
    drop(node);
    place.assert_encrypted();

    let node = start(place.command(Some("key")));

    node.assert_filled();
    place.assert_encrypted();
}

#[rstest]
fn a_node_with_data_encrypts_it_at_the_first_start_with_a_key(place: Place) {
    start(place.command(None)).fill();
    let before = place.holding("secret");
    for name in ["catalog.json", "cluster_settings.json", "templates.json"] {
        assert!(before.iter().any(|file| file == name), "{before:?}");
    }

    let node = start(place.command(Some("key")));

    node.assert_filled();
    place.assert_encrypted();
}

/// People put them there themselves, before and after the first start.
#[rstest]
#[case::databases_of_the_geoip_processor("ingest-geoip", "a.mmdb")]
#[case::models("_ml/models/0", "model.onnx")]
#[case::dictionaries_of_analyzers("analysis/hunspell/en", "en.dic")]
fn files_of_people_stay_as_they_are(place: Place, #[case] folder: &str, #[case] file: &str) {
    let folder = format!("data/{folder}");
    fs::create_dir_all(place.at(&folder)).expect("create a directory");
    fs::write(place.at(&format!("{folder}/{file}")), "a file").expect("write a file");

    drop(start(place.command(Some("key"))));

    let path = format!("{folder}/{file}");
    assert_eq!(place.holding("a file"), [path.trim_start_matches("data/")]);
}

#[rstest]
fn encrypted_data_needs_its_key(place: Place) {
    drop(start(place.command(Some("key"))));
    place.write_key("other", &key(8));

    assert_eq!(
        place.refusal(place.command(None)),
        "edgewit: DIR/data is encrypted: set encryption.key_file to the file with its key\n"
    );
    let refusal = place.refusal(place.command(Some("other")));
    assert!(
        refusal.contains("does not hold the key this data was encrypted with"),
        "{refusal}"
    );
    drop(start(place.command(Some("key"))));
}

#[rstest]
fn a_key_file_that_cannot_be_used_is_named_but_not_quoted(place: Place) {
    place.write_key("password", "changeme");
    let refusal = place.refusal(place.command(Some("password")));
    assert!(
        refusal.starts_with("edgewit: encryption.key_file DIR/password: must hold 32 random bytes"),
        "{refusal}"
    );
    assert!(!refusal.contains("changeme"), "{refusal}");
    let refusal = place.refusal(place.command(Some("missing")));
    assert!(
        refusal.starts_with("edgewit: encryption.key_file DIR/missing: No such file"),
        "{refusal}"
    );
}

#[rstest]
fn a_key_next_to_the_data_is_refused(place: Place) {
    fs::create_dir(place.at("data")).expect("create data_dir");
    place.write_key("data/key", &key(7));
    assert_eq!(
        place.refusal(place.command(Some("data/key"))),
        "edgewit: encryption.key_file DIR/data/key: must be outside data_dir: whoever has the disk would have the key \
         too\n"
    );
}

#[rstest]
fn a_repository_directory_that_holds_the_data_is_refused(place: Place) {
    let mut command = place.command(Some("key"));
    command.env("EDGEWIT_PATH__REPO", place.0.path());
    let refusal = place.refusal(command);
    assert!(
        refusal.starts_with(
            "edgewit: path.repo DIR holds data_dir, which encryption.key_file encrypts: give it a directory"
        ),
        "{refusal}"
    );
}

#[rstest]
fn a_changed_key_opens_the_data_and_the_old_one_no_longer(place: Place) {
    start(place.command(Some("key"))).fill();
    place.write_key("new", &key(8));
    let mut change = place.command(Some("new"));
    change.env("EDGEWIT_ENCRYPTION__OLD_KEY_FILE", place.at("key"));

    start(change).assert_filled();

    let refusal = place.refusal(place.command(Some("key")));
    assert!(
        refusal.contains("does not hold the key this data was encrypted with"),
        "{refusal}"
    );
    start(place.command(Some("new"))).assert_filled();
    place.assert_encrypted();
}

#[rstest]
fn encryption_is_turned_off_and_the_key_is_not_needed_any_more(place: Place) {
    start(place.command(Some("key"))).fill();
    let mut decrypt = place.command(Some("key"));
    decrypt.env("EDGEWIT_ENCRYPTION__DECRYPT", "true");

    start(decrypt).assert_filled();

    let sealed = place.files(|bytes| bytes.starts_with(b"EDGEWIT\x01"));
    assert_eq!(sealed, [""; 0]);
    assert!(!place.at("data/encryption.json").exists());
    start(place.command(None)).assert_filled();
}

/// The stolen device's snapshots come back on another device that has the repository's key, and on no other.
#[rstest]
fn snapshots_are_encrypted_and_restored_elsewhere_with_their_key(place: Place) {
    place.write_key("shared", &key(9));
    let command = |shared: bool| {
        let mut command = place.command(None);
        command.env("EDGEWIT_PATH__REPO", place.at("repo"));
        if shared {
            command.env(
                "EDGEWIT_ENCRYPTION__REPOSITORY_KEY_FILE",
                place.at("shared"),
            );
        }
        command
    };
    let register = |node: &Running| {
        let body = r#"{"type":"fs","settings":{"location":"r"}}"#;
        node.request("PUT", "/_snapshot/r", body)
    };
    let node = start(command(true));
    node.fill();
    assert!(register(&node).starts_with("HTTP/1.1 200"));
    let taken = node.request("PUT", "/_snapshot/r/s?wait_for_completion=true", "");
    assert!(taken.contains("SUCCESS"), "{taken}");
    drop(node);
    let plain = place.files_in("repo", |bytes| !bytes.starts_with(b"EDGEWIT\x01"));
    assert_eq!(plain, ["r/_encryption.json"]);
    fs::remove_dir_all(place.at("data")).expect("lose the device");

    let without = start(command(false));
    assert!(register(&without).starts_with("HTTP/1.1 200"));
    let refused = without.request("GET", "/_snapshot/r/_all", "");
    assert!(
        refused.contains("set encryption.repository_key_file"),
        "{refused}"
    );
    drop(without);

    let node = start(command(true));
    assert!(register(&node).starts_with("HTTP/1.1 200"));
    let restored = node.request(
        "POST",
        "/_snapshot/r/s/_restore?wait_for_completion=true",
        "",
    );
    assert!(restored.contains(r#""failed":0"#), "{restored}");
    let found = node.request("GET", "/secretindex/_search?q=secretfield:secretvalue", "");
    assert!(found.contains(r#""_id":"1""#), "{found}");
}

#[rstest]
fn a_key_file_others_can_read_gets_a_warning(place: Place) {
    place.write_key("password", "changeme");
    let shown = |mode| {
        fs::set_permissions(place.at("password"), Permissions::from_mode(mode))
            .expect("change the mode");
        let output = place.command(Some("password")).output().expect("run");
        let logged = [output.stdout, output.stderr].concat();
        String::from_utf8_lossy(&logged).contains("encryption.key_file")
            && String::from_utf8_lossy(&logged).contains("other users can read")
    };
    assert!(shown(0o644));
    assert!(!shown(0o600));
}
