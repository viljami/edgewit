use edgewit_testkit_kerberos::{SERVICE, keytab};
use rstest::rstest;

use super::*;

fn authc(kind: &str) -> Authc {
    let text = format!(
        "_meta: {{type: config, config_version: 2}}\nconfig: {{dynamic: {{authc: {{k: {{http_authenticator: {{type: {kind}}}, \
         authentication_backend: {{type: noop}}}}, b: {{http_authenticator: {{type: basic}}}}}}}}}}"
    );
    edgewit_security::authc::parse(&text, std::path::Path::new("/"), &|_| None).expect("a file")
}

fn settings(principals: &[&str], file: Option<&std::path::Path>) -> Kerberos {
    Kerberos {
        acceptor_principal: principals.iter().map(|&name| name.to_owned()).collect(),
        acceptor_keytab_filepath: file.map(Into::into),
    }
}

#[test]
fn a_domain_for_tickets_needs_the_keys_of_the_service() {
    let dir = tempfile::tempdir().expect("a directory");
    let file = dir.path().join("http.keytab");
    std::fs::write(&file, keytab()).expect("a keytab");
    let kerberos = authc("kerberos");
    let refusal = |settings: &Kerberos| acceptor(&kerberos, settings).unwrap_err();
    assert!(
        acceptor(&kerberos, &settings(&[SERVICE], Some(&file)))
            .expect("keys")
            .is_some()
    );
    for incomplete in [settings(&[SERVICE], None), settings(&[], Some(&file))] {
        assert!(refusal(&incomplete).starts_with("config.yml: authc.k: kerberos needs "));
    }
    let other = refusal(&settings(&["HTTP/other"], Some(&file)));
    assert!(
        other.ends_with("http.keytab has no AES key for [HTTP/other]"),
        "{other}"
    );
    let missing = refusal(&settings(&[SERVICE], Some(&dir.path().join("none"))));
    assert!(
        missing.starts_with("cannot read security.kerberos.acceptor_keytab_filepath"),
        "{missing}"
    );
    // Without such a domain nothing is read.
    let none = acceptor(
        &authc("clientcert"),
        &settings(&["HTTP/other"], Some(&file)),
    );
    assert!(none.expect("nothing to do").is_none());
}

#[rstest]
#[case("Negotiate YWJj", Some("YWJj"))]
#[case(" negotiate  YWJj ", Some("YWJj"))]
#[case("Basic YWJj", None)]
#[case("Negotiate", None)]
fn a_token_comes_with_its_scheme(#[case] header: &str, #[case] expected: Option<&str>) {
    assert_eq!(token(header), expected);
}
