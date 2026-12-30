use rstest::rstest;

use super::*;

const TWO: &str = "text\n-----BEGIN CERTIFICATE-----\nAQID\nBA==\n-----END CERTIFICATE-----\n-----BEGIN X509 CRL-----\nBQ==\n-----END X509 CRL-----\n";

#[rstest]
#[case::certificate("CERTIFICATE", vec![1, 2, 3, 4])]
#[case::another("CRL", vec![5])]
fn the_blocks_with_a_label_are_read(#[case] label: &str, #[case] expected: Vec<u8>) {
    assert_eq!(blocks(TWO, label), Some(vec![expected.clone()]));
    assert_eq!(blocks(&TWO.replace('\n', " "), label), Some(vec![expected]));
}

#[rstest]
#[case::no_end("-----BEGIN CERTIFICATE-----\nAQID")]
#[case::another_end("-----BEGIN CERTIFICATE-----\nAQID\n-----END PRIVATE KEY-----")]
#[case::no_base64("-----BEGIN CERTIFICATE-----\n!\n-----END CERTIFICATE-----")]
fn a_damaged_block_is_noticed(#[case] text: &str) {
    assert_eq!(blocks(text, "CERTIFICATE"), None);
}
