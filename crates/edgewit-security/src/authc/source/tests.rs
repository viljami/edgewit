use rstest::rstest;

use super::*;

#[rstest]
#[case::https(
    "https://id.example.com/keys?a=b#c",
    true,
    "id.example.com:443",
    "/keys?a=b"
)]
#[case::http("http://localhost", false, "localhost:80", "/")]
#[case::a_port("http://localhost:8080/", false, "localhost:8080", "/")]
#[case::a_query_alone("https://id?x", true, "id:443", "/?x")]
#[case::version_6("https://[::1]/a", true, "[::1]:443", "/a")]
#[case::version_6_and_port("https://[::1]:8443/a", true, "[::1]:8443", "/a")]
fn an_address_has_its_parts(
    #[case] url: &str,
    #[case] https: bool,
    #[case] server: &str,
    #[case] path: &str,
) {
    let expected = Address {
        https,
        server: server.to_owned(),
        path: path.to_owned(),
    };
    assert_eq!(Address::read(url), Ok(expected));
}

#[rstest]
#[case::another_scheme("ldap://id", "is not an http:// or https:// address")]
#[case::no_server("https:///keys", "is not an http:// or https:// address")]
#[case::an_empty_port("https://id:/keys", "is not an http:// or https:// address")]
#[case::a_space("https://id/a b", "is not an http:// or https:// address")]
#[case::a_password("https://a:changeme@id/", "must not hold a user name or a password")]
fn another_text_is_no_address(#[case] url: &str, #[case] why: &str) {
    let refusal = Address::read(url).expect_err("refused");
    assert!(refusal.contains(why), "{refusal}");
    assert!(!refusal.contains("changeme"), "{refusal}");
}

#[test]
fn relative_paths_start_in_the_directory() {
    let mut tls = Tls {
        pemtrustedcas_filepath: Some("ca.pem".into()),
        pemkey_filepath: Some("/etc/key.pem".into()),
        ..Tls::default()
    };
    tls.start_in(Path::new("/config"));
    assert_eq!(
        tls.pemtrustedcas_filepath.as_deref(),
        Some(Path::new("/config/ca.pem"))
    );
    assert_eq!(
        tls.pemkey_filepath.as_deref(),
        Some(Path::new("/etc/key.pem"))
    );
    assert_eq!(tls.pemcert_filepath, None);
}
