use rstest::rstest;
use serde_json::{Map, Value, json};

use super::{Mode, Remote, check, check_enabled, configured, entry};

fn flat(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

#[test]
fn seeds_are_kept_as_a_list() {
    assert_eq!(
        check("cluster.remote.edge.seeds", &json!("a:9300, b:9300")).unwrap(),
        json!(["a:9300", "b:9300"])
    );
    assert_eq!(
        check("cluster.remote.edge.seeds", &json!(["a:9300"])).unwrap(),
        json!(["a:9300"])
    );
}

#[rstest]
#[case::no_port(
    "cluster.remote.edge.seeds",
    json!(["edge"]),
    "remote hosts need to be configured as [host:port], found [edge] instead"
)]
#[case::bad_port("cluster.remote.edge.seeds", json!("edge:x"), "failed to parse port")]
#[case::zero_port(
    "cluster.remote.edge.proxy_address",
    json!("edge:0"),
    "port number must be > 0 but was: [0]"
)]
#[case::bad_mode(
    "cluster.remote.edge.mode",
    json!("tunnel"),
    "No enum constant org.opensearch.transport.RemoteConnectionStrategy.ConnectionStrategy.TUNNEL"
)]
#[case::bad_flag(
    "cluster.remote.edge.skip_unavailable",
    json!("yes"),
    "Failed to parse value [yes] as only [true] or [false] are allowed."
)]
#[case::empty_alias(
    "cluster.remote..seeds",
    json!(["a:1"]),
    "remote clusters must not have the empty string as its key"
)]
fn refused_values(#[case] name: &str, #[case] value: Value, #[case] reason: &str) {
    let error = check(name, &value).unwrap_err();
    assert_eq!(error.body()["error"]["reason"], reason);
}

#[test]
fn a_setting_without_an_address_is_refused() {
    let settings = flat(&[("cluster.remote.edge.skip_unavailable", json!("true"))]);
    assert_eq!(
        check_enabled(&settings).unwrap_err().body()["error"]["reason"],
        "Cannot configure setting [cluster.remote.edge.skip_unavailable] if remote cluster is not enabled."
    );
    let settings = flat(&[
        ("cluster.remote.edge.skip_unavailable", json!("true")),
        ("cluster.remote.edge.seeds", json!(["a:9300"])),
    ]);
    assert!(check_enabled(&settings).is_ok());
}

#[test]
fn remotes_are_read_from_the_settings() {
    let settings = flat(&[
        ("cluster.remote.edge.seeds", json!(["a:9300"])),
        ("cluster.remote.edge.skip_unavailable", json!("true")),
        ("cluster.remote.hq.mode", json!("proxy")),
        ("cluster.remote.hq.proxy_address", json!("hq:9300")),
        ("search.max_buckets", json!("10")),
    ]);
    let remotes = configured(&settings);
    assert_eq!(
        remotes["edge"],
        Remote {
            alias: "edge".to_owned(),
            mode: Mode::Sniff,
            seeds: vec!["a:9300".to_owned()],
            proxy_address: None,
            skip_unavailable: true,
        }
    );
    assert_eq!(remotes["hq"].addresses(), ["hq:9300"]);
}

#[test]
fn info_entries_have_opensearchs_shape() {
    let settings = flat(&[("cluster.remote.edge.seeds", json!(["a:9300"]))]);
    assert_eq!(
        entry(&configured(&settings)["edge"], 1),
        json!({
            "connected": true, "mode": "sniff", "seeds": ["a:9300"], "num_nodes_connected": 1,
            "max_connections_per_cluster": 3, "initial_connect_timeout": "30s", "skip_unavailable": false,
        })
    );
    let settings = flat(&[
        ("cluster.remote.hq.mode", json!("proxy")),
        ("cluster.remote.hq.proxy_address", json!("hq:9300")),
    ]);
    assert_eq!(
        entry(&configured(&settings)["hq"], 0),
        json!({
            "connected": false, "mode": "proxy", "proxy_address": "hq:9300", "server_name": "",
            "num_proxy_sockets_connected": 0, "max_proxy_socket_connections": 18,
            "initial_connect_timeout": "30s", "skip_unavailable": false,
        })
    );
}
