//! The audit event of the configuration a node started with (ADR 0076), through the built binary. Every secret here is
//! fake.

use std::{process::Stdio, time::Duration};

use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt as _, BufReader},
    process::Command,
    time::timeout,
};

const DEADLINE: Duration = Duration::from_secs(30);

const AUDIT: &str = "_meta:\n  type: audit\n  config_version: 2\nconfig:\n  enabled: true\n  compliance:\n    \
                     enabled: true\n    external_config: true\n";

#[tokio::test]
async fn a_start_records_the_settings_and_the_environment_without_their_secrets() {
    let dir = tempfile::tempdir().expect("a directory");
    let config = dir.path().join("security");
    std::fs::create_dir(&config).expect("the security configuration's directory");
    std::fs::write(config.join("audit.yml"), AUDIT).expect("audit.yml");
    let settings = dir.path().join("edgewit.toml");
    std::fs::write(&settings, "[cluster]\nname = \"site-1\"\n").expect("edgewit.toml");
    let mut node = Command::new(env!("CARGO_BIN_EXE_edgewit"))
        .arg("--config")
        .arg(&settings)
        .env_clear()
        .env("EDGEWIT_DATA_DIR", dir.path().join("data"))
        .env("EDGEWIT_BIND", "127.0.0.1:0")
        .env("EDGEWIT_SECURITY__CONFIG_DIR", &config)
        .env(
            "OPENSEARCH_INITIAL_ADMIN_PASSWORD",
            "changeme-Correct-Horse-7",
        )
        .env("plugins.security.audit.type", "debug")
        .env("plugins.security.compliance.salt", "changeme-16-byte")
        .env("LANG", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn edgewit");
    let mut lines = BufReader::new(node.stdout.take().expect("its output")).lines();

    let event = timeout(DEADLINE, async {
        while let Some(line) = lines.next_line().await.expect("a line") {
            let event: Value = serde_json::from_str(&line).unwrap_or_default();
            if event["audit_category"] == "COMPLIANCE_EXTERNAL_CONFIG" {
                return event;
            }
        }
        panic!("the node stopped without the event");
    })
    .await
    .expect("the event in time");

    let body = event["audit_request_body"].as_str().expect("a body");
    assert!(!body.contains("changeme"), "{body}");
    let body: Value = serde_json::from_str(body).expect("JSON");
    let shown = &body["external_configuration"];
    assert_eq!(shown["opensearch_yml"]["cluster"]["name"], "site-1");
    assert_eq!(
        shown["opensearch_yml"]["security"]["audit"]["type"],
        "debug"
    );
    assert_eq!(
        shown["opensearch_yml"]["security"]["compliance"]["salt"],
        "***REDACTED***"
    );
    assert_eq!(shown["os_environment"]["LANG"], "C");
    assert_eq!(
        shown["os_environment"]["OPENSEARCH_INITIAL_ADMIN_PASSWORD"],
        "***REDACTED***"
    );
}
