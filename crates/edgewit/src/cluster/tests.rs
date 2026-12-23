use edgewit_core::{aggs::values::Key as Bucket, search::sort::Key as Sort};
use rstest::rstest;
use serde::Serialize;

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

/// During a rolling upgrade, nodes of two releases send each other keys by their place in the enum.
#[rstest]
#[case::sort_long(Sort::Long(0), 0)]
#[case::sort_double(Sort::Double(0.0), 1)]
#[case::sort_text(Sort::Text(None), 2)]
#[case::sort_score(Sort::Score(0.0), 3)]
#[case::sort_doc(Sort::Doc(0), 4)]
#[case::sort_index(Sort::Index(String::new()), 5)]
#[case::sort_unsigned(Sort::Unsigned(0), 6)]
#[case::bucket_long(Bucket::Long(0), 0)]
#[case::bucket_double(Bucket::Double(0.0), 1)]
#[case::bucket_text(Bucket::Text("".into()), 2)]
#[case::bucket_big(Bucket::Big(0), 3)]
fn a_key_keeps_its_place_between_releases(#[case] key: impl Serialize, #[case] place: u8) {
    let sent = postcard::to_allocvec(&key).unwrap();
    assert_eq!(sent.first(), Some(&place));
}
