use rstest::rstest;

use super::{cidr, decode, encode, next};

#[rstest]
#[case::v4("192.168.1.10", "192.168.1.10")]
#[case::v6("2001:db8::1", "2001:db8::1")]
#[case::v6_long("2001:0db8:0000:0000:0000:0000:0000:0001", "2001:db8::1")]
#[case::loopback("::1", "::1")]
#[case::mapped_v4("::ffff:10.0.0.1", "10.0.0.1")]
fn an_address_comes_back_as_opensearch_writes_it(#[case] text: &str, #[case] shown: &str) {
    let indexed = encode(text).unwrap();
    assert_eq!(indexed.len(), 32);
    assert_eq!(decode(&indexed).as_deref(), Some(shown));
}

#[rstest]
#[case::word("not-an-ip")]
#[case::short("10.0.0")]
#[case::empty("")]
fn text_that_is_no_address_is_refused(#[case] text: &str) {
    assert_eq!(encode(text), None);
}

#[test]
fn the_indexed_forms_sort_as_the_addresses() {
    let mut texts = [
        "10.0.0.2",
        "9.255.255.255",
        "10.0.0.10",
        "::1",
        "2001:db8::1",
    ];
    texts.sort_by_key(|text| encode(text).unwrap());
    assert_eq!(
        texts,
        [
            "::1",
            "9.255.255.255",
            "10.0.0.2",
            "10.0.0.10",
            "2001:db8::1"
        ]
    );
}

#[rstest]
#[case::v4_block("10.0.0.0/8", "10.0.0.0", "10.255.255.255")]
#[case::v4_host("10.1.2.3/32", "10.1.2.3", "10.1.2.3")]
#[case::v4_unaligned("10.1.2.3/24", "10.1.2.0", "10.1.2.255")]
#[case::v6_block(
    "2001:db8::/32",
    "2001:db8::",
    "2001:db8:ffff:ffff:ffff:ffff:ffff:ffff"
)]
#[case::everything("::/0", "::", "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff")]
fn a_cidr_block_spans_its_addresses(#[case] text: &str, #[case] first: &str, #[case] last: &str) {
    let (low, high) = cidr(text).unwrap();
    assert_eq!(decode(&low).as_deref(), Some(first));
    assert_eq!(decode(&high).as_deref(), Some(last));
}

#[rstest]
#[case::v4_too_long("10.0.0.0/33")]
#[case::no_prefix("10.0.0.0")]
#[case::bad_prefix("10.0.0.0/x")]
fn a_bad_cidr_block_is_refused(#[case] text: &str) {
    assert_eq!(cidr(text), None);
}

#[test]
fn addresses_follow_each_other() {
    let after = |text: &str| next(&encode(text).unwrap()).and_then(|next| decode(&next));
    assert_eq!(after("10.0.0.255").as_deref(), Some("10.0.1.0"));
    assert_eq!(after("255.255.255.255").as_deref(), Some("::1:0:0:0"));
    assert_eq!(after("ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"), None);
}
