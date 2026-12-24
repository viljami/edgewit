use rstest::rstest;

use super::*;

fn connector(denied: &[&str]) -> Connector {
    let config = Notifications {
        host_deny_list: denied.iter().map(|entry| (*entry).to_owned()).collect(),
        ..Notifications::default()
    };
    Connector::new(&config).expect("a connector")
}

#[rstest]
#[case::in_a_network("10.1.2.3", true)]
#[case::before_a_network("9.255.255.255", false)]
#[case::after_a_network("11.0.0.0", false)]
#[case::an_address("192.0.2.7", true)]
#[case::the_next_address("192.0.2.8", false)]
#[case::as_ipv6("::ffff:10.1.2.3", true)]
#[case::in_an_ipv6_network("2001:db8::1", true)]
#[case::another_ipv6_network("2001:db9::1", false)]
#[case::the_metadata_of_a_cloud("169.254.169.254", true)]
#[case::the_metadata_as_ipv6("::ffff:169.254.169.254", true)]
#[case::the_link("fe80::1", true)]
#[case::this_machine("127.0.0.1", false)]
#[case::no_machine("0.0.0.0", false)]
#[case::no_machine_as_ipv6("::", false)]
fn an_address_is_denied(#[case] address: &str, #[case] denied: bool) {
    let connector = connector(&["10.0.0.0/8", "192.0.2.7", "2001:db8::/32", "db.example"]);
    let address = address.parse().expect("an address");
    assert_eq!(connector.denies(address), denied);
}

#[rstest]
#[case::name("localhost")]
#[case::other_case("LocalHost")]
#[case::with_a_dot("localhost.")]
#[case::address("127.0.0.1")]
#[case::ipv6("[::1]")]
#[case::no_address("0.0.0.0")]
#[case::no_address_as_ipv6("[::]")]
#[tokio::test]
async fn nothing_goes_to_a_denied_host(#[case] host: &str) {
    let connector = connector(&["LOCALHOST", "127.0.0.0/8", "::1"]);
    let why = connector.open(host, 9).await.expect_err("it is denied");
    assert_eq!(
        why,
        format!("{host} is denied: see notifications.host_deny_list")
    );
}

#[tokio::test]
async fn a_server_that_is_not_there_is_named() {
    let port = edgewit_testkit_ports::free_port();
    let connector = connector(&[]);
    let why = connector.open("127.0.0.1", port).await.expect_err("no");
    let start = format!("Connect to 127.0.0.1:{port} failed: ");
    assert!(why.starts_with(&start), "{why}");
}

#[test]
fn authorities_that_cannot_be_read_stop_the_start() {
    let config = Notifications {
        ca_file: Some("/nowhere/ca.pem".into()),
        ..Notifications::default()
    };
    let why = Connector::new(&config).expect_err("no file");
    assert!(
        why.starts_with("cannot read notifications.ca_file "),
        "{why}"
    );
}
