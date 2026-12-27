//! The expected names are those of OpenSearch 3.10.1 with the same settings and certificates.

use rstest::rstest;
use serde_json::json;

use super::*;
use crate::fixtures::certificate::of;

const WHOLE: &str = "CN=ann,OU=dev,OU=ops,O=Example";
const NAMES: &[(u8, &[u8])] = &[
    (0x82, b"ann.example.com"),
    (0x82, b"Other.example.org"),
    (0x81, b"ann@example.com"),
    (0x86, b"spiffe://example.com/ann"),
    (0x87, &[10, 1, 2, 3]),
];

fn domain(config: &Value) -> Result<ClientCert, String> {
    ClientCert::new(config.as_object().cloned().unwrap_or_default())
}

#[rstest]
#[case::whole(json!({}), WHOLE)]
#[case::common_name(json!({"username_attribute": "cn"}), "ann")]
#[case::spelled_out(json!({"username_attribute": " DN: CN "}), "ann")]
#[case::most_specific(json!({"username_attribute": "ou"}), "dev")]
#[case::missing(json!({"username_attribute": "uid"}), WHOLE)]
#[case::empty(json!({"username_attribute": ""}), WHOLE)]
#[case::dns(json!({"username_attribute": "san:dnsname"}), "ann.example.com")]
#[case::any_dns(json!({"username_attribute": "san:DNSName:"}), "ann.example.com")]
#[case::matching(json!({"username_attribute": "SAN:dnsname:*.EXAMPLE.org"}), "Other.example.org")]
#[case::no_match(json!({"username_attribute": "san:dnsname:x*"}), WHOLE)]
#[case::email(json!({"username_attribute": "san:rfc822name:*@example.com"}), "ann@example.com")]
#[case::uri(
    json!({"username_attribute": "san:uniformresourceidentifier:spiffe://*"}),
    "spiffe://example.com/ann"
)]
#[case::ends_with_a_slash(json!({"username_attribute": "san:uniformresourceidentifier:x*/"}), WHOLE)]
#[case::ip(json!({"username_attribute": "san:ipaddress"}), "10.1.2.3")]
fn a_certificate_names_its_user(#[case] config: Value, #[case] name: &str) {
    let user = domain(&config).unwrap().user(&of("ann", NAMES)).unwrap();
    assert_eq!(user.name, name);
    assert_eq!(user.backend_roles, [""; 0]);
}

#[rstest]
#[case::subject("ou", &["dev", "ops"])]
#[case::alternatives("san:dnsname", &["ann.example.com", "Other.example.org"])]
#[case::missing("uid", &[])]
fn a_certificate_gives_roles(#[case] attribute: &str, #[case] roles: &[&str]) {
    let domain = domain(&json!({"roles_attribute": attribute})).unwrap();
    let user = domain.user(&of("ann", NAMES)).unwrap();
    assert_eq!(user.name, WHOLE);
    assert_eq!(user.backend_roles, roles);
}

#[test]
fn a_role_counts_once_and_only_sixteen_names_do() {
    let names: Vec<Vec<u8>> = (0..20).map(|at| format!("n{at}").into_bytes()).collect();
    let mut names: Vec<(u8, &[u8])> = names.iter().map(|name| (0x82, &name[..])).collect();
    names[1] = names[0];
    let domain = domain(&json!({"roles_attribute": "san:dnsname"})).unwrap();
    let roles = domain.user(&of("ann", &names)).unwrap().backend_roles;
    assert_eq!(roles.len(), 15);
    assert_eq!(roles.last().unwrap(), "n15");
}

#[rstest]
#[case::pattern("CN=ann,*", true)]
#[case::whole(WHOLE, true)]
#[case::only_the_name("ann", false)]
fn users_can_be_skipped(#[case] pattern: &str, #[case] is_skipped: bool) {
    let domain =
        domain(&json!({"username_attribute": "cn", "skip_users": ["x", pattern]})).unwrap();
    assert_eq!(domain.user(&of("ann", &[])).is_none(), is_skipped);
}

#[test]
fn an_empty_name_is_nobody() {
    let domain = domain(&json!({"username_attribute": "cn"})).unwrap();
    assert!(domain.user(&of("", &[])).is_none());
}

#[rstest]
#[case::unknown_setting(json!({"user_attribute": "cn"}), "user_attribute")]
#[case::other_source(json!({"username_attribute": "x:cn"}), "username_attribute: [x:cn]")]
#[case::kind(json!({"roles_attribute": "san:othername"}), "roles_attribute: [san:othername]")]
#[case::regex(json!({"username_attribute": "san:dnsname:/a.*/"}), "only *")]
#[case::one_character(json!({"username_attribute": "san:dnsname:a?"}), "only *")]
fn a_setting_without_effect_is_refused(#[case] config: Value, #[case] part: &str) {
    let why = domain(&config).unwrap_err();
    assert!(why.contains(part), "{why}");
}
