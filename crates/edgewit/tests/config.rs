//! Configuration of the built binary (spec §6, ADR 0003): TOML file, `EDGEWIT_*` env vars, defaults, fail fast.
//!
//! Each test spawns the real binary with a cleared environment, so stray `EDGEWIT_*` variables on the host never
//! leak in.

use std::{
    collections::BTreeSet, fs::Permissions, os::unix::fs::PermissionsExt, path::PathBuf,
    process::Stdio, sync::Mutex, time::Duration,
};

use rstest::{fixture, rstest};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    time::{Instant, sleep, timeout},
};

/// How long the binary has to exit or to serve (the criteria's "within 5 s").
const DEADLINE: Duration = Duration::from_secs(5);

/// A temporary directory used both as `data_dir` and to hold the config file.
#[fixture]
fn temp_dir() -> TempDir {
    tempfile::tempdir().expect("create temp dir")
}

/// The directory as a TOML literal string.
fn toml_path(dir: &TempDir) -> String {
    format!("'{}'", dir.path().display())
}

/// Writes `contents` to `edgewit.toml` in `dir` and returns its path.
fn write_config(dir: &TempDir, contents: &str) -> PathBuf {
    let path = dir.path().join("edgewit.toml");
    std::fs::write(&path, contents).expect("write config file");
    path
}

/// Spawns the binary with exactly `args` and `env`.
fn spawn(args: &[&str], env: &[(&str, &str)]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_edgewit"))
        .args(args)
        .env_clear()
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn edgewit binary")
}

/// Runs the binary and expects it to exit with code 1 within the deadline. Returns its stderr.
async fn startup_error(args: &[&str], env: &[(&str, &str)]) -> String {
    let child = spawn(args, env);
    let output = timeout(DEADLINE, child.wait_with_output())
        .await
        .unwrap_or_else(|_| {
            panic!("edgewit did not exit within {DEADLINE:?} (args {args:?}, env {env:?})")
        })
        .expect("wait for edgewit");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(1),
        "exit status {:?}, stderr: {stderr}",
        output.status
    );
    stderr
}

/// Runs the binary with `contents` as its `--config` file and a `data_dir` set by `EDGEWIT_DATA_DIR`.
async fn startup_error_with_file(dir: &TempDir, contents: &str, env: &[(&str, &str)]) -> String {
    let path = write_config(dir, contents);
    let data_dir = dir.path().to_str().expect("utf-8 temp path");
    let mut env = env.to_vec();
    env.push(("EDGEWIT_DATA_DIR", data_dir));
    startup_error(&["--config", path.to_str().expect("utf-8 path")], &env).await
}

fn assert_mentions(stderr: &str, needles: &[&str]) {
    for needle in needles {
        assert!(
            stderr.contains(needle),
            "stderr should contain {needle:?}, was: {stderr}"
        );
    }
}

#[rstest]
#[case::file_key("writer_memroy_mb = 50\n", &[], "writer_memroy_mb")]
#[case::env_var("", &[("EDGEWIT_PORT", "9200")], "EDGEWIT_PORT")]
#[case::nested_key("[log]\ncolour = true\n", &[], "log.colour")]
#[tokio::test]
async fn t001_ac19_unknown_key_or_variable_fails_startup(
    temp_dir: TempDir,
    #[case] contents: &str,
    #[case] env: &[(&str, &str)],
    #[case] culprit: &str,
) {
    let stderr = startup_error_with_file(&temp_dir, contents, env).await;

    assert_mentions(&stderr, &[culprit]);
}

#[rstest]
#[case::bind("bind = \"nope\"\n", &[], &["bind", "nope"])]
#[case::writer_memory_below_minimum("writer_memory_mb = 10\n", &[], &["writer_memory_mb", "10"])]
#[case::writer_memory_wrong_type("writer_memory_mb = \"fifty\"\n", &[], &["writer_memory_mb", "fifty"])]
#[case::log_level("[log]\nlevel = \"loud\"\n", &[], &["log.level", "loud"])]
#[case::max_body_bytes("[limits]\nmax_body_bytes = -1\n", &[], &["limits.max_body_bytes", "-1"])]
#[case::security_enabled("[security]\nenabled = \"yes\"\n", &[], &["security.enabled", "yes"])]
#[case::env_log_level("", &[("EDGEWIT_LOG__LEVEL", "loud")], &["EDGEWIT_LOG__LEVEL", "loud"])]
#[tokio::test]
async fn t001_ac20_invalid_value_fails_startup(
    temp_dir: TempDir,
    #[case] contents: &str,
    #[case] env: &[(&str, &str)],
    #[case] culprits: &[&str],
) {
    let stderr = startup_error_with_file(&temp_dir, contents, env).await;

    assert_mentions(&stderr, culprits);
}

/// Spec §6: `writer_memory_mb` has a minimum of 15. Pins the boundary on both sides.
#[rstest]
#[case::at_minimum("15", Some(15))]
#[case::below_minimum("14", None)]
fn t001_ac20_writer_memory_mb_minimum_is_15(
    temp_dir: TempDir,
    #[case] value: &str,
    #[case] accepted: Option<u64>,
) {
    let path = write_config(&temp_dir, &format!("writer_memory_mb = {value}\n"));
    let args = [
        "--config".to_owned(),
        path.to_str().expect("utf-8 path").to_owned(),
    ];
    let data_dir = temp_dir
        .path()
        .to_str()
        .expect("utf-8 temp path")
        .to_owned();
    let env = [("EDGEWIT_DATA_DIR".to_owned(), data_dir)];

    let result = edgewit::config::load(args, env);

    match (result, accepted) {
        (Ok(config), Some(expected)) => assert_eq!(config.writer_memory_mb, expected),
        (Err(err), None) => assert_mentions(&err.to_string(), &["writer_memory_mb", value]),
        (Ok(config), None) => panic!(
            "{value} should be rejected, got writer_memory_mb = {}",
            config.writer_memory_mb
        ),
        (Err(err), Some(_)) => panic!("{value} should be accepted: {err}"),
    }
}

#[tokio::test]
async fn t001_ac21_missing_data_dir_fails_startup() {
    let stderr = startup_error(&[], &[]).await;

    assert_mentions(&stderr, &["data_dir"]);
}

#[rstest]
#[case::missing_file(None)]
#[case::invalid_toml(Some("bind = \n"))]
#[tokio::test]
async fn t001_ac22_unreadable_config_file_fails_startup(
    temp_dir: TempDir,
    #[case] contents: Option<&str>,
) {
    let path = match contents {
        Some(contents) => write_config(&temp_dir, contents),
        None => temp_dir.path().join("does-not-exist.toml"),
    };
    let path = path.to_str().expect("utf-8 path");
    let data_dir = temp_dir.path().to_str().expect("utf-8 temp path");

    let stderr = startup_error(&["--config", path], &[("EDGEWIT_DATA_DIR", data_dir)]).await;

    assert_mentions(&stderr, &[path]);
}

/// A `data_dir` the catalog cannot live in (ADR 0005: `Catalog::open` proves it is a writable directory).
enum UnusableDataDir {
    RegularFile,
    ReadOnlyDirectory,
}

impl UnusableDataDir {
    fn create_in(&self, dir: &TempDir) -> PathBuf {
        match self {
            Self::RegularFile => {
                let path = dir.path().join("data-file");
                std::fs::write(&path, "not a directory").expect("write regular file");
                path
            }
            Self::ReadOnlyDirectory => {
                let path = dir.path().join("read-only");
                std::fs::create_dir(&path).expect("create directory");
                std::fs::set_permissions(&path, Permissions::from_mode(0o555))
                    .expect("make directory read-only");
                // Root may write to it all the same. Nobody makes files in /proc.
                if std::fs::write(path.join("probe"), "").is_ok() {
                    return PathBuf::from("/proc");
                }
                path
            }
        }
    }
}

/// Port 0 keeps a binary that wrongly starts from fighting other tests over a port before the deadline fails it.
#[rstest]
#[case::regular_file(UnusableDataDir::RegularFile)]
#[case::read_only_directory(UnusableDataDir::ReadOnlyDirectory)]
#[tokio::test]
async fn t040_ac27_unusable_data_dir_fails_startup(
    temp_dir: TempDir,
    #[case] data_dir: UnusableDataDir,
) {
    let path = data_dir.create_in(&temp_dir);
    let path = path.to_str().expect("utf-8 temp path");

    let stderr = startup_error(
        &[],
        &[
            ("EDGEWIT_DATA_DIR", path),
            ("EDGEWIT_BIND", "127.0.0.1:0"),
            ("DISABLE_SECURITY_PLUGIN", "true"),
        ],
    )
    .await;

    assert_mentions(&stderr, &[path]);
}

/// Ports this test binary has handed out. The kernel may give a released port to the next `bind(0)`, and two
/// servers started on one port would answer each other's `GET /`.
static HANDED_OUT: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());

/// How often `start_server` tries a new port when something else took the previous one before the child bound it.
const BIND_ATTEMPTS: usize = 3;

/// A loopback port that is free right now and that no other test in this binary has been given.
async fn free_port() -> u16 {
    loop {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let port = listener.local_addr().expect("local addr").port();
        if HANDED_OUT.lock().expect("port registry").insert(port) {
            return port;
        }
    }
}

/// The status line of `GET /` on `port`, or `None` while nothing answers.
async fn get_root_status(port: u16) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .ok()?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.ok()?;
    let response = String::from_utf8_lossy(&response);
    response.lines().next().map(str::to_owned)
}

/// Polls `GET /` on `port` until the server answers, and returns the status line. If the child exits first, returns
/// its stderr as the error.
async fn wait_for_root(child: &mut Child, port: u16) -> Result<String, String> {
    let started = Instant::now();
    loop {
        if child.try_wait().expect("poll edgewit").is_some() {
            let mut stderr = String::new();
            if let Some(mut pipe) = child.stderr.take() {
                pipe.read_to_string(&mut stderr)
                    .await
                    .expect("read edgewit stderr");
            }
            return Err(stderr);
        }
        if let Some(status) = get_root_status(port).await {
            return Ok(status);
        }
        assert!(
            started.elapsed() < DEADLINE,
            "GET / on port {port} did not answer within {DEADLINE:?}"
        );
        sleep(Duration::from_millis(50)).await;
    }
}

/// A running server that has answered `GET /` with 200.
struct Server {
    child: Child,
    bind: String,
}

/// Spawns the binary on a free port with `config` (a TOML document without `bind`) written to `dir` and `env` set,
/// and waits until it answers `GET /` with 200. A port taken before the child could bind it is retried on another.
async fn start_server(dir: &TempDir, config: &str, env: &[(&str, &str)]) -> Server {
    for _ in 0..BIND_ATTEMPTS {
        let port = free_port().await;
        let bind = format!("127.0.0.1:{port}");
        let path = write_config(dir, &format!("bind = \"{bind}\"\n{config}"));
        let env: Vec<_> = [("DISABLE_SECURITY_PLUGIN", "true")]
            .into_iter()
            .chain(env.iter().copied())
            .collect();
        let mut child = spawn(&["--config", path.to_str().expect("utf-8 path")], &env);
        match wait_for_root(&mut child, port).await {
            Ok(status) => {
                assert!(
                    status.starts_with("HTTP/1.1 200"),
                    "GET / status line was {status:?}"
                );
                return Server { child, bind };
            }
            Err(stderr) if stderr.contains("cannot bind") => {}
            Err(stderr) => panic!("edgewit exited early: {stderr}"),
        }
    }
    panic!("edgewit could not bind a free port in {BIND_ATTEMPTS} attempts");
}

#[rstest]
#[tokio::test]
async fn t001_ac23_every_key_set_to_its_default_starts(temp_dir: TempDir) {
    let config = format!(
        "data_dir = {data_dir}\n\
         writer_memory_mb = 50\n\
         \n\
         [limits]\n\
         max_body_bytes = 104857600\n\
         max_concurrent_streams = 100\n\
         \n\
         [log]\n\
         level = \"info\"\n",
        data_dir = toml_path(&temp_dir),
    );

    start_server(&temp_dir, &config, &[]).await;
}

/// Starts the server on a free port with `log` as the file's `[log]` table and `env` set, waits for one `GET /`,
/// stops it and returns its bind address and stderr.
async fn stderr_after_first_request(
    dir: &TempDir,
    log: &str,
    env: &[(&str, &str)],
) -> (String, String) {
    let config = format!(
        "data_dir = {data_dir}\n\n[log]\n{log}",
        data_dir = toml_path(dir)
    );
    let Server { mut child, bind } = start_server(dir, &config, env).await;
    child.start_kill().expect("stop edgewit");
    let output = child.wait_with_output().await.expect("wait for edgewit");
    (bind, String::from_utf8_lossy(&output.stderr).into_owned())
}

/// (a) and (b) share one test: the warn run only proves filtering because the info run, with the same setup, does
/// log the line.
#[rstest]
#[tokio::test]
async fn t001_ac24_log_level_filters_the_listening_line(
    #[from(temp_dir)] info_dir: TempDir,
    #[from(temp_dir)] warn_dir: TempDir,
) {
    let (bind, info_stderr) =
        stderr_after_first_request(&info_dir, "level = \"info\"\n", &[]).await;
    assert_mentions(&info_stderr, &[&format!("listening on {bind}")]);

    let (_, warn_stderr) =
        stderr_after_first_request(&warn_dir, "", &[("EDGEWIT_LOG__LEVEL", "warn")]).await;
    assert!(
        !warn_stderr.contains("listening on"),
        "info line logged at EDGEWIT_LOG__LEVEL=warn: {warn_stderr}"
    );
}

#[rstest]
#[case::old_key_alone(&[("EDGEWIT_ENCRYPTION__OLD_KEY_FILE", "/nope/key")], &["encryption.key_file", "is needed with encryption.old_key_file"])]
#[case::decrypt_alone(&[("EDGEWIT_ENCRYPTION__DECRYPT", "true")], &["encryption.key_file", "is needed with encryption.old_key_file and encryption.decrypt"])]
#[case::read_key_alone(&[("EDGEWIT_ENCRYPTION__REPOSITORY_READ_KEY_FILE", "/nope/key")], &["encryption.repository_key_file", "is needed with encryption.repository_read_key_file"])]
#[case::cert_without_key(&[("EDGEWIT_TLS__CERT_FILE", "/nope/cert.pem")], &["tls.key_file", "is needed with tls.cert_file"])]
#[case::missing_files(
    &[("EDGEWIT_TLS__CERT_FILE", "/nope/cert.pem"), ("EDGEWIT_TLS__KEY_FILE", "/nope/key.pem")],
    &["cannot read tls.cert_file", "/nope/cert.pem"]
)]
#[tokio::test]
async fn unusable_tls_files_fail_startup(
    temp_dir: TempDir,
    #[case] tls: &[(&str, &str)],
    #[case] needles: &[&str],
) {
    let stderr = startup_error_with_file(&temp_dir, "", tls).await;

    assert_mentions(&stderr, needles);
}
