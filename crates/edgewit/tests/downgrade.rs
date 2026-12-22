//! A node refuses to start on data a newer release wrote (ADR 0134), as OpenSearch does. It then changes nothing in
//! `data_dir`, so the newer release still starts there.

use std::{
    collections::BTreeMap,
    path::Path,
    process::{Command, Output},
};

fn start(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_edgewit"))
        .env_clear()
        .env("EDGEWIT_DATA_DIR", dir)
        .output()
        .expect("run edgewit")
}

/// The names and contents of the files in `dir`.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .expect("list data_dir")
        .map(|entry| {
            let entry = entry.expect("read an entry");
            let bytes = std::fs::read(entry.path()).expect("read a file");
            (entry.file_name().to_string_lossy().into_owned(), bytes)
        })
        .collect()
}

#[test]
fn a_node_refuses_the_data_of_a_newer_release_and_leaves_it_as_it_was() {
    let dir = tempfile::tempdir().expect("create temp dir");
    std::fs::write(
        dir.path().join("node.json"),
        r#"{"cluster_uuid":"c","node_id":"n","version":"999.0.0"}"#,
    )
    .expect("write node.json");
    // Only the newer release can read this one.
    std::fs::write(dir.path().join("catalog.json"), "a newer format").expect("write catalog.json");
    let before = files(dir.path());

    let output = start(dir.path());

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr: {stderr}");
    let refusal = format!(
        "cannot downgrade a node from version [999.0.0] to version [{}]",
        env!("CARGO_PKG_VERSION")
    );
    assert!(stderr.contains(&refusal), "stderr: {stderr}");
    assert_eq!(files(dir.path()), before);
}
