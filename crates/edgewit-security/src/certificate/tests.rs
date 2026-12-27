//! The expected names are those of OpenSearch 3.10.1 for the same certificates.

use rstest::rstest;

use super::*;
use crate::fixtures::certificate::{
    COMMON_NAME, ORGANIZATION, UNIT, UTF8, der, of, value as encoded,
};

fn named(kind: &[u8], tag: u8, value: &[u8]) -> Certificate {
    Certificate::new(&[der(&[&[(kind, tag, value)]], &[])]).expect("a certificate")
}

#[test]
fn a_name_starts_with_its_most_specific_part() {
    let certificate = of("ann", &[]);
    assert_eq!(certificate.principal, "CN=ann,OU=dev,OU=ops,O=Example");
    assert_eq!(certificate.chain, 1);
    assert_eq!(certificate.subjects, ["CN=ann,OU=dev,OU=ops,O=Example"]);
    let values = |kind: &str| certificate.subject(kind).collect::<Vec<_>>();
    assert_eq!(values("OU"), ["dev", "ops"]);
    assert_eq!(values("ou"), ["dev", "ops"]);
    assert_eq!(values("UID"), [""; 0]);
}

#[rstest]
#[case::plain("ann", "ann", "ann")]
#[case::beyond_ascii("Jörg  日本😀", "Jörg  日本😀", "Jörg  日本😀")]
#[case::spaces_around("  a  ", r"\ \ a", "  a")]
#[case::only_spaces("  ", r"\ ", " ")]
#[case::nothing("", "", "")]
#[case::special(
    r#"a,b=c+d<e>f#g;h"i\j k"#,
    r#"a\,b\=c\+d\<e\>f\#g\;h\"i\\j k"#,
    r#"a,b=c+d<e>f#g;h"i\j k"#
)]
fn what_has_a_meaning_in_a_name_is_escaped(
    #[case] name: &str,
    #[case] written: &str,
    #[case] value: &str,
) {
    let certificate = named(COMMON_NAME, UTF8, name.as_bytes());
    assert_eq!(certificate.principal, format!("CN={written}"));
    assert_eq!(certificate.subject("cn").collect::<Vec<_>>(), [value]);
}

#[rstest]
#[case::printable(0x13, b"ann", "ann")]
#[case::ia5(0x16, b"a@b", "a@b")]
#[case::general(0x1b, b"ann", "ann")]
#[case::teletex(0x14, b"J\xf6rg", "Jörg")]
#[case::bmp(0x1e, b"\0J\0\xf6", "Jö")]
#[case::universal(0x1c, b"\0\0\0J\0\x01\xf6\0", "J😀")]
#[case::numeric(0x12, b"123", "#1203313233")]
#[case::integer(0x02, b"\x05", "#020105")]
fn values_may_have_many_encodings(#[case] tag: u8, #[case] bytes: &[u8], #[case] text: &str) {
    // The lengths in OpenSearch's answers are short ones.
    let principal = named(COMMON_NAME, tag, bytes).principal;
    let long = format!("#{tag:02x}82{:04x}", bytes.len());
    let short = format!("#{tag:02x}{:02x}", bytes.len());
    assert_eq!(principal.replace(&long, &short), format!("CN={text}"));
}

/// OpenSearch refuses these. As bytes they are nobody's name.
#[rstest]
#[case::utf8(UTF8, b"a\xff")]
#[case::half_a_character(0x1e, b"\0a\0")]
#[case::half_a_pair(0x1e, b"\xd8\x3d")]
#[case::beyond_unicode(0x1c, b"\0\x11\0\0")]
#[case::part_of_a_character(0x1c, b"\0\0\0a\0")]
fn broken_text_is_written_as_bytes(#[case] tag: u8, #[case] bytes: &[u8]) {
    let principal = named(COMMON_NAME, tag, bytes).principal;
    let start = format!("CN=#{tag:02x}82");
    assert!(principal.starts_with(&start), "{principal}");
}

#[rstest]
#[case(&[0x55, 4, 4], "SURNAME")]
#[case(&[0x55, 4, 5], "SERIALNUMBER")]
#[case(&[0x55, 4, 6], "C")]
#[case(&[0x55, 4, 7], "L")]
#[case(&[0x55, 4, 8], "ST")]
#[case(&[0x55, 4, 9], "STREET")]
#[case(&[0x55, 4, 12], "T")]
#[case(&[0x55, 4, 15], "OID.2.5.4.15")]
#[case(&[0x55, 4, 42], "GIVENNAME")]
#[case(&[0x55, 4, 43], "INITIALS")]
#[case(&[0x55, 4, 44], "GENERATION")]
#[case(&[0x55, 4, 46], "DNQ")]
#[case(&[9, 146, 38, 137, 147, 242, 44, 100, 1, 1], "UID")]
#[case(&[9, 146, 38, 137, 147, 242, 44, 100, 1, 3], "OID.0.9.2342.19200300.100.1.3")]
#[case(&[9, 146, 38, 137, 147, 242, 44, 100, 1, 25], "DC")]
#[case(&[42, 134, 72, 134, 247, 13, 1, 9, 1], "EMAILADDRESS")]
#[case(&[42, 134, 72, 134, 247, 13, 1, 9, 2], "OID.1.2.840.113549.1.9.2")]
#[case(&[0x88, 0x37, 1], "OID.2.999.1")]
fn a_type_has_a_name_or_its_number(#[case] kind: &[u8], #[case] name: &str) {
    assert_eq!(named(kind, UTF8, b"v").principal, format!("{name}=v"));
}

#[test]
fn a_part_with_several_attributes_counts_as_the_first_of_them() {
    let part = [(UNIT, UTF8, &b"b"[..]), (COMMON_NAME, UTF8, b"a")];
    let organization = [(ORGANIZATION, UTF8, &b"z"[..])];
    let certificate = Certificate::new(&[der(&[&part, &organization], &[])]).unwrap();
    assert_eq!(certificate.principal, "O=z,CN=a+OU=b");
    assert_eq!(certificate.subject("cn").count(), 1);
    assert_eq!(certificate.subject("ou").count(), 0);
    let twice = [(COMMON_NAME, UTF8, &b"B"[..]), (COMMON_NAME, UTF8, b"a")];
    let certificate = Certificate::new(&[der(&[&twice], &[])]).unwrap();
    assert_eq!(certificate.principal, "CN=a+CN=B");
}

#[test]
fn alternative_names_are_read_by_their_kind() {
    let v6 = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1).octets();
    let mapped = Ipv4Addr::new(10, 0, 0, 1).to_ipv6_mapped().octets();
    let certificate = of(
        "ann",
        &[
            (0x82, b"a.example.com"),
            (0x81, b"ann@example.com"),
            (0xa0, b"\x06\0"),
            (0x82, b"b.example.com"),
            (0x82, b"\xff"),
            (0x86, b"spiffe://example.com/ann"),
            (0x87, &[10, 1, 2, 3]),
            (0x87, &[10, 1]),
            (0x87, &v6),
            (0x87, &mapped),
        ],
    );
    let names = |kind| certificate.alternatives(kind).collect::<Vec<_>>();
    assert_eq!(names(Alternative::Dns), ["a.example.com", "b.example.com"]);
    assert_eq!(names(Alternative::Email), ["ann@example.com"]);
    assert_eq!(names(Alternative::Uri), ["spiffe://example.com/ann"]);
    assert_eq!(
        names(Alternative::Ip),
        ["10.1.2.3", "2001:db8:0:0:0:0:0:1", "10.0.0.1"]
    );
}

#[test]
fn what_names_nobody_is_no_certificate() {
    assert!(Certificate::new(&[der(&[], &[(0x81, b"ann@example.com")])]).is_none());
    assert!(Certificate::new(&[der(&[&[]], &[])]).is_none());
    assert!(Certificate::new(&[[0x30, 0]]).is_none());
    assert!(Certificate::new(&[[0; 0]; 0]).is_none());
}

#[test]
fn the_first_certificate_of_a_chain_is_the_client() {
    let issuer = der(&[&[(COMMON_NAME, UTF8, b"ca")]], &[]);
    let client = der(&[&[(COMMON_NAME, UTF8, b"ann")]], &[]);
    let certificate = Certificate::new(&[client, issuer]).unwrap();
    assert_eq!(certificate.principal, "CN=ann");
    assert_eq!(certificate.chain, 2);
}

/// A certificate of version 1 has no version and no extensions.
#[test]
fn a_certificate_may_have_no_extensions() {
    let nothing = encoded(0x30, &[]);
    let name = [encoded(0x06, COMMON_NAME), encoded(UTF8, b"ann")].concat();
    let subject = encoded(0x30, &encoded(0x31, &encoded(0x30, &name)));
    let content = [
        encoded(0x02, &[1]),
        nothing.repeat(3),
        subject,
        nothing.clone(),
    ];
    let whole = encoded(0x30, &encoded(0x30, &content.concat()));
    let certificate = Certificate::new(&[whole]).unwrap();
    assert_eq!(certificate.principal, "CN=ann");
    assert_eq!(certificate.alternatives(Alternative::Dns).count(), 0);
}
