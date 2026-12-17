use rstest::rstest;

use super::with_port;

#[rstest]
#[case::bare_host("seed-1", "seed-1:9300")]
#[case::host_and_port("seed-1:9301", "seed-1:9301")]
#[case::ipv4("10.0.0.1", "10.0.0.1:9300")]
#[case::ipv4_and_port("10.0.0.1:9305", "10.0.0.1:9305")]
#[case::ipv6("::1", "[::1]:9300")]
#[case::ipv6_and_port("[::1]:9305", "[::1]:9305")]
fn seed_hosts_get_the_default_transport_port(#[case] host: &str, #[case] expected: &str) {
    assert_eq!(with_port(host, 9300), expected);
}
