use std::path::Path;

use rstest::rstest;

use super::*;
use crate::config::tests::load_env;

#[rstest]
#[case::cert_without_key("EDGEWIT_TLS__CERT_FILE", "tls.key_file")]
#[case::key_without_cert("EDGEWIT_TLS__KEY_FILE", "tls.cert_file")]
fn tls_needs_both_files(#[case] var: &str, #[case] missing: &str) {
    let err = load_env(&[("EDGEWIT_DATA_DIR", "/tmp/x"), (var, "/certs/x.pem")]).unwrap_err();
    assert!(err.to_string().contains(missing), "{err}");
}

#[rstest]
#[case::unset(&[], None, ClientAuth::Optional)]
#[case::optional(&[("EDGEWIT_TLS__CLIENT_CA_FILE", "/ca.pem")], Some("/ca.pem"), ClientAuth::Optional)]
#[case::required(
    &[("EDGEWIT_TLS__CLIENT_CA_FILE", "/ca.pem"), ("EDGEWIT_TLS__CLIENT_AUTH", "required")],
    Some("/ca.pem"),
    ClientAuth::Required
)]
fn client_certificates_come_from_the_environment(
    #[case] more: &[(&str, &str)],
    #[case] file: Option<&str>,
    #[case] auth: ClientAuth,
) {
    let mut vars = vec![
        ("EDGEWIT_DATA_DIR", "/tmp/x"),
        ("EDGEWIT_TLS__CERT_FILE", "/cert.pem"),
        ("EDGEWIT_TLS__KEY_FILE", "/key.pem"),
    ];
    vars.extend_from_slice(more);
    let tls = load_env(&vars).unwrap().tls;
    assert_eq!(tls.client_ca_file.as_deref(), file.map(Path::new));
    assert_eq!(tls.client_auth, auth);
}

#[rstest]
#[case::no_https(&[("EDGEWIT_TLS__CLIENT_CA_FILE", "/ca.pem")], "tls.cert_file")]
#[case::no_authority(&[("EDGEWIT_TLS__CLIENT_AUTH", "required")], "tls.client_ca_file")]
#[case::unknown(&[("EDGEWIT_TLS__CLIENT_AUTH", "maybe")], "tls.client_auth")]
fn client_certificates_need_what_checks_them(#[case] more: &[(&str, &str)], #[case] key: &str) {
    let mut vars = vec![("EDGEWIT_DATA_DIR", "/tmp/x")];
    vars.extend_from_slice(more);
    let err = load_env(&vars).unwrap_err();
    assert!(err.to_string().contains(key), "{err}");
}

#[test]
fn lists_of_revoked_certificates_come_from_the_environment() {
    let tls = load_env(&[
        ("EDGEWIT_DATA_DIR", "/tmp/x"),
        ("EDGEWIT_TLS__CERT_FILE", "/cert.pem"),
        ("EDGEWIT_TLS__KEY_FILE", "/key.pem"),
        ("EDGEWIT_TLS__CLIENT_CA_FILE", "/ca.pem"),
        ("EDGEWIT_TLS__CLIENT_CRL_FILE", "/crl.pem"),
        ("EDGEWIT_TLS__CLIENT_CRL_WHOLE_CHAIN", "true"),
    ])
    .unwrap()
    .tls;
    assert_eq!(tls.client_crl_file.as_deref(), Some(Path::new("/crl.pem")));
    assert!(tls.client_crl_whole_chain);
}

#[rstest]
#[case::no_authority(("EDGEWIT_TLS__CLIENT_CRL_FILE", "/crl.pem"), "tls.client_ca_file")]
#[case::no_list(("EDGEWIT_TLS__CLIENT_CRL_WHOLE_CHAIN", "true"), "tls.client_crl_file")]
fn lists_need_an_authority(#[case] var: (&str, &str), #[case] missing: &str) {
    let err = load_env(&[("EDGEWIT_DATA_DIR", "/tmp/x"), var]).unwrap_err();
    assert!(err.to_string().contains(missing), "{err}");
}
