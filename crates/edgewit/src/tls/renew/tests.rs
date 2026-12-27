use std::{fs, path::Path, sync::Arc};

use rcgen::{CertificateParams, CertifiedIssuer, DnType, KeyPair, date_time_ymd};
use rstest::rstest;
use tempfile::TempDir;

use super::Identity;

const NOW: &str = "2026-12-27T12:00:00.5Z";

/// The certificate of the node `node` for `localhost`.
fn node() -> CertificateParams {
    let mut params = CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
    params.distinguished_name.push(DnType::CommonName, "node");
    params.not_before = date_time_ymd(2026, 1, 1);
    params.not_after = date_time_ymd(2027, 1, 1);
    params
}

fn authority(name: &str) -> CertifiedIssuer<'static, KeyPair> {
    let mut params = CertificateParams::default();
    params.distinguished_name.push(DnType::CommonName, name);
    CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap()
}

/// Writes the certificate `params`, signed by `authority`, and its key to `cert.pem` and `key.pem` in `dir`.
fn write(dir: &Path, params: &CertificateParams, authority: &str) {
    let key = KeyPair::generate().unwrap();
    let issuer = self::authority(authority);
    let certificate = params.signed_by(&key, &issuer).unwrap();
    fs::write(dir.join("cert.pem"), certificate.pem()).unwrap();
    fs::write(dir.join("key.pem"), key.serialize_pem()).unwrap();
}

/// The certificate of a node, in a new directory where [`renew`] can change it.
pub(crate) fn identity() -> (TempDir, Arc<Identity>) {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), &node(), "test-ca");
    let own = authority("test-ca");
    let authorities = super::details(&[own.der().clone()]);
    let (cert, key) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
    let identity = Identity::read("tls", &cert, &key, authorities).unwrap();
    (dir, identity)
}

/// Writes a new certificate of the same node, which lasts till the first of January `year`.
pub(crate) fn renewed(dir: &Path, year: i32) {
    let mut params = node();
    params.not_after = date_time_ymd(year, 1, 1);
    write(dir, &params, "test-ca");
}

#[test]
fn new_connections_get_the_new_certificate() {
    let (dir, identity) = identity();
    let before = identity.current();
    renewed(dir.path(), 2028);
    assert_eq!(identity.details()[0].not_after, "2027-01-01T00:00:00Z");

    identity.renew(NOW).unwrap();

    assert_eq!(identity.details()[0].not_after, "2028-01-01T00:00:00Z");
    assert_ne!(identity.current().cert, before.cert);
}

#[rstest]
#[case::another_name(
    |params: &mut CertificateParams| params.distinguished_name.push(DnType::CommonName, "x"),
    "test-ca",
    "New certificates do not have valid Subject DNs. Current Subject DNs: [CN=node] new Subject DNs: [CN=x]"
)]
#[case::another_authority(
    |_: &mut CertificateParams| (),
    "x",
    "New certificates do not have valid Issuer DNs. Current Issuer DNs: [CN=test-ca] new Issuer DNs: [CN=x]"
)]
#[case::another_address(
    |params: &mut CertificateParams| params.subject_alt_names.clear(),
    "test-ca",
    "New certificates do not have valid SANs. Current SANs: [[[2, localhost]]] new SANs: []"
)]
#[case::an_old_one(
    |params: &mut CertificateParams| params.not_after = date_time_ymd(2026, 12, 27),
    "test-ca",
    "NotAfter: 2026-12-27T00:00:00Z"
)]
#[case::one_for_later(
    |params: &mut CertificateParams| params.not_before = date_time_ymd(2026, 12, 28),
    "test-ca",
    "NotBefore: 2026-12-28T00:00:00Z"
)]
fn another_certificate_is_refused(
    #[case] change: impl Fn(&mut CertificateParams),
    #[case] authority: &str,
    #[case] why: &str,
) {
    let (dir, identity) = identity();
    let before = identity.current();
    let mut params = node();
    change(&mut params);
    write(dir.path(), &params, authority);

    assert_eq!(identity.renew(NOW), Err(why.to_owned()));
    assert_eq!(identity.current().cert, before.cert);
}

#[test]
fn a_key_of_another_certificate_is_refused() {
    let (dir, identity) = identity();
    let key = KeyPair::generate().unwrap().serialize_pem();
    fs::write(dir.path().join("key.pem"), key).unwrap();

    let why = identity.renew(NOW).unwrap_err();

    assert!(
        why.starts_with("tls.key_file does not fit tls.cert_file"),
        "{why}"
    );
}

#[rstest]
#[case::the_first_second("2026-01-01T00:00:00Z")]
#[case::the_last_second("2027-01-01T00:00:00Z")]
fn a_certificate_is_valid_from_its_first_to_its_last_second(#[case] now: &str) {
    let (_dir, identity) = identity();
    assert_eq!(identity.renew(now), Ok(()));
}
