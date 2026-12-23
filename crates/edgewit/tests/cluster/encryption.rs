//! Nodes with `encryption.key_file` in a cluster (ADR 0160). Each encrypts its own disk; what they send each other does
//! not depend on it.

use std::{fs, path::Path};

use http::Method;

use super::Cluster;

/// The files under `dir` that hold something and are not encrypted.
pub fn plain(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).expect("list a directory") {
        let path = entry.expect("read an entry").path();
        if path.is_dir() {
            found.extend(plain(&path));
            continue;
        }
        let bytes = fs::read(&path).expect("read a file");
        if !bytes.is_empty() && !bytes.starts_with(b"EDGEWIT\x01") {
            found.push(path.file_name().expect("a name").display().to_string());
        }
    }
    found.sort();
    found
}

/// The setting that names a key file, which it writes into `dir`.
pub fn key_file(dir: &Path) -> (String, String) {
    let key = dir.join("key");
    fs::write(&key, "07".repeat(32)).expect("write an obviously fake key");
    let setting = "EDGEWIT_ENCRYPTION__KEY_FILE".to_owned();
    (setting, key.display().to_string())
}

/// Gives a key to the nodes that start from now on.
pub fn encrypt(cluster: &mut Cluster) {
    let setting = key_file(cluster.dir.path());
    cluster.env.push(setting);
}

/// A running cluster is encrypted one node at a time, and keeps its data and its votes. Both kinds of replication
/// work between nodes with and without encryption.
#[tokio::test(flavor = "multi_thread")]
async fn a_cluster_is_encrypted_node_by_node() {
    let mut cluster = Cluster::start().await;
    for (index, replication) in [("documents", "DOCUMENT"), ("segments", "SEGMENT")] {
        let body = format!(
            r#"{{"settings":{{"number_of_shards":2,"number_of_replicas":2,"index.replication.type":"{replication}"}}}}"#
        );
        let (status, answer) = cluster
            .call(0, Method::PUT, &format!("/{index}"), Some(&body))
            .await;
        assert_eq!(status, 200, "{answer}");
    }
    encrypt(&mut cluster);

    for at in 0..3 {
        let lines: String = ["documents", "segments"]
            .map(|index| format!("{{\"index\":{{\"_index\":\"{index}\"}}}}\n{{\"n\":{at}}}\n"))
            .concat();
        let (_, answer) = cluster
            .call(at, Method::POST, "/_bulk?refresh=true", Some(&lines))
            .await;
        assert_eq!(answer["errors"], false, "{answer}");
        cluster.stop(at).await;
        cluster.restart(at);
        cluster
            .wait(at, "/_cluster/health", |health| {
                health["status"] == "green" && health["number_of_nodes"] == 4
            })
            .await;
        let dir = &cluster.nodes[at].data_dir;
        assert_eq!(plain(dir), ["encryption.json", "node.json"]);
    }

    for index in ["documents", "segments"] {
        for at in 0..3 {
            let path = format!("/{index}/_count?preference=_local");
            cluster.wait(at, &path, |count| count["count"] == 3).await;
        }
    }
}
