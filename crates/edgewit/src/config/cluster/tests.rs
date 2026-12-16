use std::io::Write;

use rstest::rstest;

use crate::config::{Config, ConfigError, load};

fn load_env(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
    let mut env = vec![("EDGEWIT_DATA_DIR".to_owned(), "/tmp/x".to_owned())];
    env.extend(
        vars.iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
    );
    load(Vec::<String>::new(), env)
}

#[test]
fn defaults_describe_one_node_holding_every_role() {
    let config = load_env(&[]).unwrap();
    assert_eq!(config.cluster.name, "edgewit");
    assert_eq!(config.node.name, "edgewit");
    assert_eq!(
        config.node.roles,
        ["cluster_manager", "data", "ingest", "remote_cluster_client"]
    );
    assert_eq!(config.discovery.kind, "single-node");
}

#[test]
fn the_opensearch_image_variables_set_the_same_keys() {
    let config = load_env(&[
        ("cluster.name", "logs"),
        ("node.name", "edge-1"),
        ("node.roles", "data, master"),
        ("discovery.type", "single-node"),
        ("node.attr.zone", "a"),
    ])
    .unwrap();
    assert_eq!(config.cluster.name, "logs");
    assert_eq!(config.node.name, "edge-1");
    assert_eq!(config.node.roles, ["data", "master"]);
    assert_eq!(config.node.attr.get("zone").map(String::as_str), Some("a"));
}

#[test]
fn edgewit_variables_win_over_the_opensearch_ones() {
    let config = load_env(&[
        ("cluster.name", "from-opensearch"),
        ("EDGEWIT_CLUSTER__NAME", "from-edgewit"),
    ])
    .unwrap();
    assert_eq!(config.cluster.name, "from-edgewit");
}

#[test]
fn a_config_file_sets_them_under_their_own_tables() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    writeln!(
        file,
        "data_dir = \"/tmp/x\"\n[cluster]\nname = \"c\"\n[node]\nname = \"n\"\nroles = [\"data\", \"cluster_manager\"]\n[node.attr]\nrack = \"r1\"\n[discovery]\ntype = \"single-node\""
    )
    .unwrap();
    let args = [
        "--config".to_owned(),
        file.path().to_str().unwrap().to_owned(),
    ];
    let config = load(args, Vec::new()).unwrap();
    assert_eq!(
        (config.cluster.name.as_str(), config.node.name.as_str()),
        ("c", "n")
    );
    assert_eq!(config.node.attr.get("rack").map(String::as_str), Some("r1"));
}

#[rstest]
#[case::zen_discovery(&[("discovery.type", "zen")], &["discovery.type", "single-node", "single node"])]
#[case::seed_hosts(&[("discovery.seed_hosts", "a:9300,b:9300")], &["discovery.seed_hosts", "single node"])]
#[case::initial_masters(
    &[("cluster.initial_master_nodes", "a")],
    &["cluster.initial_cluster_manager_nodes", "single node"]
)]
#[case::no_data_role(&[("node.roles", "cluster_manager")], &["node.roles", "[data]"])]
#[case::unknown_role(&[("node.roles", "data,cluster_manager,cook")], &["node.roles", "[cook]"])]
#[case::colon_in_name(&[("cluster.name", "a:b")], &["cluster.name", "':'"])]
fn settings_one_node_cannot_honour_fail_fast(
    #[case] vars: &[(&str, &str)],
    #[case] needles: &[&str],
) {
    let message = load_env(vars).unwrap_err().to_string();
    for needle in needles {
        assert!(message.contains(needle), "{needle:?} not in: {message}");
    }
}
