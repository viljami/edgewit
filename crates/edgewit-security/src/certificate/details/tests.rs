use rstest::rstest;

use super::{Details, SHORT_YEAR, date, decimal};
use crate::fixtures::certificate::{COMMON_NAME, ORGANIZATION, UTF8, value};

const LONG_YEAR: u8 = 0x18;

/// A certificate with the serial number, the issuer's names, the dates and the content after the subject.
fn der(serial: &[u8], issuer: &[(&[u8], &str)], after: &[u8]) -> Vec<u8> {
    let name = |parts: &[(&[u8], &str)]| {
        let parts = parts.iter().map(|(kind, text)| {
            let attribute = [value(0x06, kind), value(UTF8, text.as_bytes())].concat();
            value(0x31, &value(0x30, &attribute))
        });
        value(0x30, &parts.collect::<Vec<_>>().concat())
    };
    let dates = [
        value(SHORT_YEAR, b"261222161836Z"),
        value(LONG_YEAR, b"20770121161837Z"),
    ];
    let content = [
        value(0xa0, &value(0x02, &[2])),
        value(0x02, serial),
        value(0x30, &[]),
        name(issuer),
        value(0x30, &dates.concat()),
        name(&[(COMMON_NAME, "node")]),
        after.to_vec(),
    ];
    value(0x30, &value(0x30, &content.concat()))
}

/// The extension with the names, as OpenSSL writes `subjectAltName=DNS:localhost,IP:127.0.0.1,email:a@b,URI:urn:x`.
fn names() -> Vec<u8> {
    let names = [
        value(0x82, b"localhost"),
        value(0x87, &[127, 0, 0, 1]),
        value(0x81, b"a@b"),
        value(0x86, b"urn:x"),
    ];
    let extension = [
        value(0x06, &[0x55, 0x1d, 0x11]),
        value(0x04, &value(0x30, &names.concat())),
    ];
    let extensions = value(0x30, &value(0x30, &extension.concat()));
    [value(0x30, &[]), value(0xa3, &extensions)].concat()
}

#[test]
fn a_certificate_is_described() {
    let issuer = [(ORGANIZATION, "Example"), (COMMON_NAME, "test-ca")];
    let details = Details::new(&der(&[0, 0xff, 1], &issuer, &names())).expect("details");

    let expected = Details {
        issuer_dn: "CN=test-ca,O=Example".to_owned(),
        subject_dn: "CN=node".to_owned(),
        san: "[[2, localhost], [7, 127.0.0.1], [1, a@b], [6, urn:x]]".to_owned(),
        serial_number: "65281".to_owned(),
        not_before: "2026-12-22T16:18:36Z".to_owned(),
        not_after: "2077-01-21T16:18:37Z".to_owned(),
    };
    assert_eq!(details, expected);
}

#[test]
fn a_certificate_may_lack_names() {
    let details = Details::new(&der(&[1], &[], &[])).expect("details");

    assert_eq!((details.issuer_dn.as_str(), details.san.as_str()), ("", ""));
    assert_eq!(Details::new(b"no certificate"), None);
}

#[rstest]
#[case::zero(&[0], "0")]
#[case::one_byte(&[255], "255")]
#[case::a_carry(&[1, 0], "256")]
#[case::twenty_bytes(&[0xff; 20], "1461501637330902918203684832716283019655932542975")]
fn a_number_is_shown_in_decimal(#[case] bytes: &[u8], #[case] expected: &str) {
    assert_eq!(decimal(bytes), expected);
}

#[rstest]
#[case::this_century(SHORT_YEAR, "491231235959Z", Some("2049-12-31T23:59:59Z"))]
#[case::the_last_one(SHORT_YEAR, "500101000000Z", Some("1950-01-01T00:00:00Z"))]
#[case::a_long_year(LONG_YEAR, "19500101000000Z", Some("1950-01-01T00:00:00Z"))]
#[case::another_zone(SHORT_YEAR, "491231235959+0100", None)]
#[case::no_seconds(SHORT_YEAR, "4912312359Z", None)]
#[case::letters(SHORT_YEAR, "49123123595xZ", None)]
#[case::nothing(SHORT_YEAR, "Z", None)]
fn dates_are_in_iso_8601(#[case] tag: u8, #[case] text: &str, #[case] expected: Option<&str>) {
    assert_eq!(date(tag, text.as_bytes()).as_deref(), expected);
}
