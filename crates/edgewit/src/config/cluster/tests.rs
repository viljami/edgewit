use std::io::Write;

use rstest::rstest;

use crate::config::{Config, ConfigError, load};

/// Loads with `vars` and security off, which a cluster without security files and mutual TLS needs.
fn load_env(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
    let mut env = vec![
        ("EDGEWIT_DATA_DIR".to_owned(), "/tmp/x".to_owned()),
        ("DISABLE_SECURITY_PLUGIN".to_owned(), "true".to_owned()),
    ];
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
#[case::zen_without_seeds(
    &[("discovery.type", "zen")],
    &["discovery.seed_hosts", "must name at least one node"]
)]
#[case::seed_hosts_on_a_single_node(
    &[("discovery.type", "single-node"), ("discovery.seed_hosts", "a:9300,b:9300")],
    &["discovery.seed_hosts", "[single-node]"]
)]
#[case::initial_masters_on_a_single_node(
    &[("discovery.type", "single-node"), ("cluster.initial_master_nodes", "a")],
    &["cluster.initial_cluster_manager_nodes", "[single-node]"]
)]
#[case::unknown_discovery_type(&[("discovery.type", "multicast")], &["discovery.type", "[multicast]"])]
#[case::bad_seed_host(&[("discovery.seed_hosts", "http://a")], &["discovery.seed_hosts", "[http://a]"])]
#[case::no_data_role(&[("node.roles", "cluster_manager")], &["node.roles", "[data]"])]
#[case::search_and_data(
    &[("node.roles", "search,data"), ("discovery.seed_hosts", "a")],
    &["node.roles", "search role cannot be combined with any other role on a node"]
)]
#[case::unknown_role(&[("node.roles", "data,cluster_manager,cook")], &["node.roles", "[cook]"])]
#[case::colon_in_name(&[("cluster.name", "a:b")], &["cluster.name", "':'"])]
#[case::transport_tls_without_ca(
    &[("EDGEWIT_TRANSPORT__TLS__CERT_FILE", "c.pem"), ("EDGEWIT_TRANSPORT__TLS__KEY_FILE", "k.pem")],
    &["transport.tls.ca_file"]
)]
#[case::transport_tls_ca_only(&[("EDGEWIT_TRANSPORT__TLS__CA_FILE", "ca.pem")], &["transport.tls.cert_file"])]
fn settings_that_cannot_run_fail_fast(#[case] vars: &[(&str, &str)], #[case] needles: &[&str]) {
    let message = load_env(vars).unwrap_err().to_string();
    for needle in needles {
        assert!(message.contains(needle), "{needle:?} not in: {message}");
    }
}

#[rstest]
#[case::seed_hosts(&[("discovery.seed_hosts", "a,b:9301")])]
#[case::initial_managers(&[("cluster.initial_cluster_manager_nodes", "edgewit")])]
#[case::explicit(&[("discovery.type", "zen"), ("discovery.seed_hosts", "a")])]
fn cluster_settings_select_zen_discovery(#[case] vars: &[(&str, &str)]) {
    let config = load_env(vars).unwrap();

    assert_eq!(config.discovery.kind, "zen");
    assert!(config.discovery.is_cluster());
}

#[test]
fn a_cluster_node_may_hold_any_roles() {
    let config = load_env(&[("discovery.seed_hosts", "a"), ("node.roles", "ingest")]).unwrap();

    assert_eq!(config.node.roles, ["ingest"]);
}

#[test]
fn transport_keys_come_from_the_opensearch_variables() {
    let config = load_env(&[
        ("discovery.seed_hosts", "a"),
        ("transport.port", "9310"),
        ("transport.host", "127.0.0.1"),
        ("transport.publish_host", "edge-1.local"),
    ])
    .unwrap();

    assert_eq!(config.transport.port, 9310);
    assert_eq!(config.transport.host, Some([127, 0, 0, 1].into()));
    assert_eq!(
        config.transport.publish_host.as_deref(),
        Some("edge-1.local")
    );
}

#[test]
fn the_transport_port_defaults_to_opensearchs() {
    assert_eq!(load_env(&[]).unwrap().transport.port, 9300);
}

#[test]
fn index_definition_files_are_refused_in_a_cluster() {
    let message = load_env(&[
        ("discovery.seed_hosts", "a"),
        ("EDGEWIT_INDEX_DEFINITIONS_DIR", "/tmp/definitions"),
    ])
    .unwrap_err()
    .to_string();

    assert!(message.contains("index_definitions_dir"), "{message}");
}

#[test]
fn transport_tls_takes_all_three_files() {
    let config = load_env(&[
        ("EDGEWIT_TRANSPORT__TLS__CERT_FILE", "/certs/node.pem"),
        ("EDGEWIT_TRANSPORT__TLS__KEY_FILE", "/certs/node-key.pem"),
        ("EDGEWIT_TRANSPORT__TLS__CA_FILE", "/certs/ca.pem"),
    ])
    .unwrap();
    let files = config.transport.tls.files().unwrap();
    assert_eq!(
        (files.cert, files.key, files.ca),
        (
            std::path::Path::new("/certs/node.pem"),
            std::path::Path::new("/certs/node-key.pem"),
            std::path::Path::new("/certs/ca.pem")
        )
    );
    assert!(load_env(&[]).unwrap().transport.tls.files().is_none());
}
